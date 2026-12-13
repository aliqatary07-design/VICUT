// ---------------------------------------------------------------------------
// wgpu compositor (Phase 2)
// ---------------------------------------------------------------------------

pub(crate) const GRADE_WGSL: &str = r#"
fn smoothstep_e(e0: f32, e1: f32, x: f32) -> f32 {
    if (e1 <= e0) { return select(0.0, 1.0, x >= e1); }
    let t = clamp((x - e0) / (e1 - e0), 0.0, 1.0);
    return t * t * (3.0 - 2.0 * t);
}

// grade fields by index: 0 exposure, 1 brightness, 2 contrast,
// 3 saturation, 4 temperature, 5 highlights, 6 shadows, 7 whites,
// 8 blacks, 9 vibrance, 10 tint (already clamped on the CPU side).
fn grade_px(rgb_in: vec3f, g: array<f32, 11>) -> vec3f {
    var rgb = rgb_in;
    let gain = exp2(g[0]) * g[1];
    rgb *= gain;
    let center = 128.0 / 255.0;
    rgb = (rgb - center) * g[2] + vec3f(center);
    let luma = dot(rgb, vec3f(0.299, 0.587, 0.114));
    rgb = luma + (rgb - luma) * g[3];
    let warm = g[4] * (60.0 / 255.0);
    rgb.r += warm;
    rgb.b -= warm;
    if (g[9] != 0.0) {
        let mx = max(rgb.r, max(rgb.g, rgb.b));
        let mn = min(rgb.r, min(rgb.g, rgb.b));
        var current = 0.0;
        if (mx > 1e-6) { current = (mx - mn) / mx; }
        let boost = 1.0 + g[9] * 0.5 * (1.0 - clamp(current, 0.0, 1.0));
        let l2 = dot(rgb, vec3f(0.299, 0.587, 0.114));
        rgb = l2 + (rgb - l2) * boost;
    }
    if (g[6] != 0.0) { rgb += g[6] * 0.25 * (1.0 - vec3f(smoothstep_e(0.0, 0.5, rgb.r), smoothstep_e(0.0, 0.5, rgb.g), smoothstep_e(0.0, 0.5, rgb.b))); }
    if (g[5] != 0.0) { rgb += g[5] * 0.25 * vec3f(smoothstep_e(0.5, 1.0, rgb.r), smoothstep_e(0.5, 1.0, rgb.g), smoothstep_e(0.5, 1.0, rgb.b)); }
    if (g[7] != 0.0) { rgb += g[7] * 0.15 * vec3f(smoothstep_e(0.8, 1.0, rgb.r), smoothstep_e(0.8, 1.0, rgb.g), smoothstep_e(0.8, 1.0, rgb.b)); }
    if (g[8] != 0.0) { rgb -= g[8] * 0.15 * (1.0 - vec3f(smoothstep_e(0.0, 0.2, rgb.r), smoothstep_e(0.0, 0.2, rgb.g), smoothstep_e(0.0, 0.2, rgb.b))); }
    if (g[10] != 0.0) { rgb.r += g[10] * 0.08; rgb.g -= g[10] * 0.08; }
    return clamp(rgb, vec3f(0.0), vec3f(1.0));
}

fn blend_ch(mode: u32, src: f32, dst: f32) -> f32 {
    switch mode {
        case 1u: { return src * dst; }
        case 2u: { return 1.0 - (1.0 - src) * (1.0 - dst); }
        case 3u: {
            if (dst <= 0.5) { return 2.0 * src * dst; }
            return 1.0 - 2.0 * (1.0 - src) * (1.0 - dst);
        }
        case 4u: { return min(src, dst); }
        case 5u: { return max(src, dst); }
        case 6u: { return abs(src - dst); }
        default: { return src; }
    }
}
"#;

/// Layer pass. Uniforms are `array<vec4<f32>, 20>` (WGSL uniform
/// arrays must stride 16 bytes per element; the Rust side packs the
/// 80 floats sequentially and the shader reads value `i` via
/// `uf(i)` = lane `i & 3` of element `i >> 2`). Index map:
/// 0,1 canvas wh · 2,3 src wh · 4,5 cropped wh · 6,7 pos ·
/// 8,9 scale · 10,11 anchor px · 12,13 crop origin px ·
/// 14 cos · 15 sin · 16 flip_h · 17 flip_v · 18 corner radius (layer px) ·
/// 19 shadow on · 20 shadow blur · 21 lut size (0 = none) ·
/// 22,23 shadow offset · 28,29,30,31 shadow r,g,b,opacity ·
/// 32..43 grade[11] · 43 mask kind (-1 off, 0 rect, 1 ellipse) ·
/// 44 mask invert · 45 mask feather px · 47,48 mask center px ·
/// 49,50 mask half px · 51,52 mask cos,sin · 54,55,56 chroma key rgb ·
/// 57 similarity · 58 smoothness · 59 spill · 60 chroma on ·
/// 61 transition kind (-1 off, 0 dissolve, 1 fade, 2 wipe, 3 slide,
/// 4 zoom, 5 blur) · 62 direction (0 left, 1 right, 2 up, 3 down) ·
/// 63 progress · 64 layer opacity · 65 blend mode · 66 trans factor.
pub(crate) const LAYER_WGSL: &str = r#"
@group(0) @binding(0) var dst_tex: texture_2d<f32>;
@group(0) @binding(1) var layer_tex: texture_2d<f32>;
@group(0) @binding(2) var lut_tex: texture_3d<f32>;
@group(0) @binding(3) var samp: sampler;
@group(0) @binding(4) var<uniform> u: array<vec4<f32>, 20>;

fn uf(i: u32) -> f32 { return u[i >> 2u][i & 3u]; }

fn layer_uv(cpos: vec2f) -> vec2f {
    let d = cpos - vec2f(uf(6), uf(7));
    let lx = (uf(14) * d.x + uf(15) * d.y) / uf(8);
    let ly = (-uf(15) * d.x + uf(14) * d.y) / uf(9);
    var sx = lx + uf(10);
    var sy = ly + uf(11);
    sx = mix(sx, uf(4) - sx, uf(16));
    sy = mix(sy, uf(5) - sy, uf(17));
    return vec2f(uf(12) + sx, uf(13) + sy);
}

fn sample_layer_at(cpos: vec2f) -> vec4f {
    let sp = layer_uv(cpos);
    return textureSampleLevel(layer_tex, samp, sp / vec2f(uf(2), uf(3)), 0.0);
}

@vertex
fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4f {
    var p = array<vec2f, 3>(vec2f(-1.0, -1.0), vec2f(3.0, -1.0), vec2f(-1.0, 3.0));
    return vec4f(p[i], 0.0, 1.0);
}

@fragment
fn fs(@builtin(position) fc: vec4f) -> @location(0) vec4f {
    let cpos = fc.xy;
    var src: vec4f;
    if (uf(61) > 4.5) { // Blur transition
        let radius = uf(63) * 12.0;
        var acc = vec4f(0.0);
        for (var oy = -1; oy <= 1; oy = oy + 1) {
            for (var ox = -1; ox <= 1; ox = ox + 1) {
                acc += sample_layer_at(cpos + vec2f(f32(ox) * radius, f32(oy) * radius));
            }
        }
        src = acc / 9.0;
    } else {
        src = sample_layer_at(cpos);
    }
    var grade = array<f32, 11>();
    for (var i = 0u; i < 11u; i = i + 1u) { grade[i] = uf(32u + i); }
    var rgb = grade_px(src.rgb, grade);
    if (uf(21) > 0.5) {
        let sz = uf(21);
        let uvw = rgb * ((sz - 1.0) / sz) + 0.5 / sz;
        rgb = textureSampleLevel(lut_tex, samp, uvw, 0.0).rgb;
    }
    var src_alpha = src.a * uf(66);
    // Wipe reveal (kind 2).
    if (uf(61) > 1.5 && uf(61) < 2.5) {
        let p = uf(63);
        var inside = true;
        switch u32(uf(62) + 0.5) {
            case 0u: { inside = cpos.x < p * uf(0); }
            case 1u: { inside = cpos.x > (1.0 - p) * uf(0); }
            case 2u: { inside = cpos.y > (1.0 - p) * uf(1); }
            default: { inside = cpos.y < p * uf(1); }
        }
        if (!inside) { src_alpha = 0.0; }
    }
    // Chroma key + despill.
    if (uf(60) > 0.5) {
        let key = vec3f(uf(54), uf(55), uf(56));
        let dist = length(rgb - key) / 1.7320508;
        src_alpha *= smoothstep_e(uf(57), uf(57) + uf(58), dist);
        let peak = max(rgb.r, rgb.b);
        if (rgb.g > peak) { rgb.g += (peak - rgb.g) * uf(59); }
    }
    // Mask.
    if (uf(43) >= -0.5) {
        let center = vec2f(uf(47), uf(48));
        let half = vec2f(uf(49), uf(50));
        let d = cpos - center;
        let rx = uf(51) * d.x + uf(52) * d.y;
        let ry = -uf(52) * d.x + uf(51) * d.y;
        var sd: f32;
        if (uf(43) < 0.5) {
            sd = max(abs(rx) - half.x, abs(ry) - half.y);
        } else {
            sd = (length(vec2f(rx / half.x, ry / half.y)) - 1.0) * min(half.x, half.y);
        }
        let feather = uf(45);
        let inside = 1.0 - smoothstep_e(-feather * 0.5, feather * 0.5, sd);
        src_alpha *= select(inside, 1.0 - inside, uf(44) > 0.5);
    }
    // Corner radius in cropped-layer space.
    if (uf(18) > 0.0) {
        let sp = layer_uv(cpos);
        let lc = sp - vec2f(uf(12), uf(13)); // cropped coords (pre-flip equivalent: radius is symmetric)
        // Note: layer_uv already applied crop offset; flip is symmetric for a rounded rect.
        let half = vec2f(uf(4), uf(5)) * 0.5;
        let r = uf(18);
        let q = abs(lc - half) - (half - vec2f(r));
        let sd = length(max(q, vec2f(0.0))) + min(max(q.x, q.y), 0.0) - r;
        src_alpha *= 1.0 - smoothstep_e(-0.5, 0.5, sd);
    }
    // Destination + shadow under the layer.
    let dst4 = textureSampleLevel(dst_tex, samp, cpos / vec2f(uf(0), uf(1)), 0.0);
    var dst_rgb = dst4.rgb;
    var dst_alpha = dst4.a;
    if (uf(19) > 0.5) {
        var acc = 0.0;
        let soff = vec2f(uf(22), uf(23));
        for (var oy = -1; oy <= 1; oy = oy + 1) {
            for (var ox = -1; ox <= 1; ox = ox + 1) {
                let bp = cpos - soff + vec2f(f32(ox) * uf(20), f32(oy) * uf(20));
                acc += sample_layer_at(bp).a;
            }
        }
        let sh_a = (acc / 9.0) * uf(31) * uf(64);
        let oa = sh_a + dst_alpha * (1.0 - sh_a);
        if (oa > 0.0) {
            dst_rgb = (vec3f(uf(28), uf(29), uf(30)) * sh_a + dst_rgb * dst_alpha * (1.0 - sh_a)) / oa;
        }
        dst_alpha = oa;
    }
    let sa = clamp(src_alpha * uf(64), 0.0, 1.0);
    let oa = sa + dst_alpha * (1.0 - sa);
    if (oa <= 0.0) { return vec4f(0.0); }
    let mode = u32(uf(65) + 0.5);
    var co = vec3f(0.0);
    for (var c = 0u; c < 3u; c = c + 1u) {
        let s = rgb[c];
        let d = dst_rgb[c];
        let bl = blend_ch(mode, s, d);
        co[c] = (sa * (1.0 - dst_alpha) * s + sa * dst_alpha * bl + (1.0 - sa) * dst_alpha * d) / oa;
    }
    return vec4f(clamp(co, vec3f(0.0), vec3f(1.0)), clamp(oa, 0.0, 1.0));
}
"#;

pub(crate) const ADJUST_WGSL: &str = r#"
@group(0) @binding(0) var src_tex: texture_2d<f32>;
@group(0) @binding(1) var samp: sampler;
@group(0) @binding(2) var<uniform> u: array<vec4<f32>, 4>;

fn uf(i: u32) -> f32 { return u[i >> 2u][i & 3u]; }
@vertex fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4f {
    var p = array<vec2f, 3>(vec2f(-1.0, -1.0), vec2f(3.0, -1.0), vec2f(-1.0, 3.0));
    return vec4f(p[i], 0.0, 1.0);
}
@fragment fn fs(@builtin(position) fc: vec4f) -> @location(0) vec4f {
    let dims = vec2f(f32(textureDimensions(src_tex).x), f32(textureDimensions(src_tex).y));
    let px = textureSampleLevel(src_tex, samp, fc.xy / dims, 0.0);
    var grade = array<f32, 11>();
    for (var i = 0u; i < 11u; i = i + 1u) { grade[i] = uf(i); }
    return vec4f(grade_px(px.rgb, grade), px.a);
}
"#;

pub(crate) const SCOPES_WGSL: &str = r#"
@group(0) @binding(0) var src_tex: texture_storage_2d<rgba8unorm, read>;
@group(0) @binding(1) var<storage, read_write> bins: array<atomic<u32>>;
@group(0) @binding(2) var<uniform> u: vec4<u32>;
@compute @workgroup_size(16, 16)
fn main(@builtin(global_invocation_id) gid: vec3u) {
    if (gid.x >= u.x || gid.y >= u.y) { return; }
    let px = textureLoad(src_tex, vec2i(gid.xy));
    let rb = u32(round(px.r * 255.0));
    let gb = u32(round(px.g * 255.0));
    let bb = u32(round(px.b * 255.0));
    atomicAdd(&bins[rb], 1u);
    atomicAdd(&bins[256u + gb], 1u);
    atomicAdd(&bins[512u + bb], 1u);
    let luma = clamp(i32(round(0.299 * f32(rb) + 0.587 * f32(gb) + 0.114 * f32(bb))), 0, 255);
    let lu = u32(luma);
    atomicAdd(&bins[768u + lu], 1u);
    let col = min(lu * 64u / 256u, 63u);
    var row_bin = 0u;
    if (u.y > 0u) { row_bin = min(gid.y * 64u / u.y, 63u); }
    atomicAdd(&bins[1024u + col * 64u + row_bin], 1u);
    let lf = f32(lu) / 255.0;
    let ub = u32(clamp(round(((f32(bb) / 255.0 - lf) * 0.5 + 0.5) * 63.0), 0.0, 63.0));
    let vb = u32(clamp(round(((f32(rb) / 255.0 - lf) * 0.5 + 0.5) * 63.0), 0.0, 63.0));
    atomicAdd(&bins[5120u + ub * 64u + vb], 1u);
}
"#;

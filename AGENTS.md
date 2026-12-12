# VICUT — Agent Engineering Guide

VICUT is a 100% native Rust video editor (GPUI 0.2.2 desktop app + pure-Rust
core/media/cli crates). No web stack, no Electron, no WebView. Target:
fast cold start and fluid editing on low-to-mid-spec Windows laptops.

## Architecture map

| Path | Role |
|---|---|
| `crates/core` (`vicut-core`) | Pure project model: tracks, clips, keyframes, time maps, transitions, captions, effects, validation. No I/O, no GPUI. Ticks are `i64` (`MediaTime`, 120_000 ticks/sec). |
| `crates/media` (`vicut-media`) | Media engine, 100% pure Rust: binary discovery (`ffmpeg`/`ffprobe` child processes), probing, frame/audio decode (raw pipes), thumbnails, waveforms, audio mixing, preview compositing, MP4 export (filter-graph argv builder + runner). Never shell out via a shell string — always `Command::args` with `OsString` paths. |
| `crates/cli` (`vicut`) | Headless CLI: `validate`, `inspect`, `export` (real MP4), `render-plan`, `edl`. |
| `apps/desktop` (`vicut-desktop`) | GPUI app: single `EditorState` entity (`src/editor.rs`) owns the project, session bin (`DesktopAsset`s), transport, undo history, settings, and decode/export jobs. Panels (`browser/preview/timeline/inspector`) are stateless views observing the editor entity. |
| `apps/desktop/src/theme.rs` | Design tokens (Indigo & Ice-White palettes, dark/light). All colors come from here — never hardcode hex in panels. |
| `apps/desktop/src/components/` | Button/Badge/Label primitives. Sharp-crisp geometry: buttons `rounded(px(5.0))`, panels `px(8.0)`, clips/badges `px(4.0)`. No pill buttons. |
| `apps/desktop/src/settings.rs` | `AppSettings` persisted to `%APPDATA%/VICUT/settings.json` (safe fallback). Settings-first: preview resolution, cache caps, FFmpeg path, theme, defaults live here — not as magic constants scattered in code. |

## Non-negotiable rules

1. **Settings-first.** Every major preference (preview resolution, RAM cache
   cap, hardware-acceleration preference, FFmpeg path, default FPS/resolution,
   auto-save interval, theme) is a field in `settings.json` with a Settings
   UI control and a sane default. No rigid hidden magic limits.
2. **Zero silent failures.** Never substitute fake durations (no silent 5s),
   blank previews, or swallowed errors. Probe/decode/audio failures surface
   in `editor.status` and in-panel diagnostics with an actionable message.
   `.ok()` on task results is forbidden unless the fallback is user-visible.
3. **Non-blocking UI.** All FFmpeg work (probe, decode, thumbnail, waveform,
   audio PCM, export) runs on background executors. Every job is keyed by a
   generation/revision token; stale results are discarded. Never decode or
   probe inside `render()`.
4. **Bounded memory.** Frame/audio caches are LRU with caps from settings.
   Superseded `RenderImage`s are evicted via `cx.drop_image(...)`.
5. **BGRA hand-off.** `vicut-media` decodes frames as BGRA; GPUI `RenderImage`
   frames are fed those bytes as-is (`image::Frame::new` over the raw buffer).
   Do not add channel swaps without checking GPUI 0.2.2's decoder behavior
   in the cargo registry source first.
6. **Windows subprocesses:** every `Command` must set
   `creation_flags(0x08000000)` (`CREATE_NO_WINDOW`) on Windows so FFmpeg
   never flashes console windows. Centralize in `crates/media`'s runner.

## GPUI 0.2.2 compile hygiene (CI on windows-latest is the compiler)

The desktop cannot be compiled on dev machines without an MSVC toolchain;
GitHub Actions (`build-desktop.yml`) is the source of truth. Rules learned
the hard way — violations cost a CI round-trip each:

- Every `.overflow_y_scroll()` / `.overflow_x_scroll()` / `.overflow_scroll()`
  element needs `.id(...)` first (stateful element requirement).
- ElementIds: only `&'static str`, `(&'static str, usize)`, or
  `SharedString::from(...)`. Never raw `String`.
- Never `.into()` on `gpui::rgb(...)`/`gpui::rgba(...)` passed to
  `.bg()`/`.text_color()`/`.border_color()` (E0283 ambiguity).
- Annotate listener event types: `cx.listener(|this, event: &gpui::MouseDownEvent, …)|`
  where inference needs it (E0282).
- Spawns use Rust 2024 form: `cx.spawn(async move |weak: WeakEntity<Self>, cx: &mut AsyncApp| { … })`.
- `Entity::update` with `cx: &mut AsyncApp` is `.update(cx, …)`, not `.update(&mut cx, …)`.
- `Entity::update` on `&mut App` returns `()`, not `Result` — no `.ok()` there.
- Check unfamiliar GPUI APIs in the cached registry source
  (`~/.cargo/registry/src/*/gpui-0.2.2/src`) before using them.
- **Blind-edit failure classes (Phase 2 CI, 18 errors, `ff70985`):** the
  desktop cannot compile locally (no MSVC/`cc`), so every name/type must be
  verified against exact source BEFORE writing: (1) struct literals need
  EVERY field — check the core struct def (`Effect.id: String` was missed
  ×3; mint ids as `format!("{clip_id}-<kind>")` like `to_effects`); (2) types
  used across desktop modules need both `use` imports (`PreviewLayer` in
  editor.rs) and `pub` fields (`scopes_image_cache` read from panels);
  (3) `insp_button`/GPUI callbacks are `Fn` — never move a non-`Copy` capture
  (`EffectMask`, `String`) out of the closure body; `.clone()` inside (9×
  E0507); (4) `Arc<T>` does not impl trait `T` — UFCS calls need
  `arc.as_ref()`, and `OnceLock<Result<Arc<T>, _>>` init must wrap with
  `.map(Arc::new)`; (5) `?` in `Result<_, String>` fns needs
  `.map_err(|e| e.to_string())?`; (6) keep ownership shapes identical to the
  working precedent in the same file — verify the precedent's ACTUAL type
  before copying (the monitor stores `Arc<RenderImage>`, not `RenderImage`);
  (7) `RenderImage` is NOT `Clone` and `&RenderImage` does NOT impl
  `Into<ImageSource>`: `img()` needs an owned `Arc<RenderImage>` (`.clone()`
  on `&RenderImage` silently clones the reference → E0277 only at MSVC CI).
  Panel-cached images are stored as `Arc<RenderImage>` exactly like
  `preview_image`/`decoded_to_image`, and superseded arcs go to
  `prev_frames_to_drop` for `cx.drop_image`. (8) `Option<T>::replace` takes
  the INNER `T`, not `Option<T>` — passing `drawn.map(...)` to replace an
  `Option<(usize, Arc<RenderImage>)>` field is E0308. To install from an
  `Option<U>` result: `if let Some(u) = opt && let Some(old) =
  field.replace((.., u))` (plain `field = opt.map(...)` only when the old
  value needs no handling). When unsure, read the precedent site in the
  same file and copy its exact shape.

## Pre-Push Desktop Audit (Zero-Warning Gate) — MANDATORY

Because the desktop crate only compiles in CI (`-D warnings`), every push
touching `apps/desktop` MUST pass this audit first. Past failures (E0308
tuple/array, `unused_mut` on closures, dead fields) all came from skipping
it — never push blind one-off CI fixes again.

1. **No speculative fields/helpers:** never add struct fields, methods, or
   enum variants "for future use" or "for Debug". Every symbol in
   `apps/desktop` needs a verified release-mode reader/caller — prove it
   with grep (definition + at least one non-test use) before pushing. Dead
   code is deleted, never hidden behind `#[allow(dead_code)]` or
   `#[expect(dead_code)]`.
2. **Audit `let mut`, closures, and `use` in the diff:** a closure that
   mutates only its parameters (not captured state) is `Fn` — never
   `let mut`. Walk every added `let mut`/`use` line in
   `git diff <last-pushed> HEAD -- apps/desktop/src` and confirm each is
   genuinely required.
3. **Verify cross-crate signatures before writing calls:** inspect the
   exact signature in `vicut-core`/`vicut-media`/`gpui` registry source
   first — return types, `Result`/`Option` wrapping, tuple vs array —
   never guess.
4. **Never fix CI errors one-by-one:** when a CI build fails, fix the
   reported error AND sweep the rest of the modified files for the same
   class of errors (dead fields, unused `mut`/imports, signature
   mismatches) before pushing again. `rustc` aborts early; the first
   errors are never necessarily the only ones.

## Workflow

- Format: `rustfmt --edition 2024` (write) then `--check` on touched files.
- Test: `cargo test -p vicut-core -p vicut-media -p vicut-cli` before commit.
- Media integration tests need an `ffmpeg` discoverable by
  `MediaBinaries::discover()` (env `VICUT_FFMPEG` → exe sibling →
  `tools/ffmpeg/` dev fallback at workspace root → PATH). They skip
  gracefully when absent.
- Commit messages: `type(scope): summary`. Push to `main`; Actions builds
  `vicut-desktop.exe` + bundled `ffmpeg.exe` as the
  `vicut-desktop-windows` artifact.

## Design tokens (Indigo & Ice-White, default: Indigo Studio Dark)

- Accent Indigo `#4F46E5`, hover `#6366F1`, active `#4338CA`, tint `rgba(99,102,241,0.16)`
- Dark canvases: app `#0D101B`, panel `#131726`, elevated `#1A2035`, borders `#262F4D` / accent `#4F46E5`, muted text `#8E9BBF`
- Light canvases: app `#EEF2F9`, panels `#F8FAFC`, elevated `#FFFFFF`, borders `#D8E0F0`, text `#111827`
- Semantics: video indigo, audio emerald `#10B981`, text amber `#F59E0B`, effects cyan `#06B6D4`, playhead/danger rose `#F43F5E`, success `#22C55E`

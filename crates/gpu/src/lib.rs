//! `vicut-gpu` — V2 compositor crate.
//!
//! Phase 2 ships two implementations of the
//! `vicut_engine_api::Compositor` contract behind the same
//! [`CompositeLayer`]s (preview == export, same shader graph):
//! - [`ReferenceCompositor`] — CPU golden model, straight-alpha
//!   per-pixel math. Headless parity tests pixel-match the wgpu path
//!   against it within ±1/255.
//! - [`WgpuCompositor`] — self-contained wgpu device (hardware
//!   adapters first, software/WARP fallback), pooled textures,
//!   ping-pong canvas passes, compute-shader scopes.
//!
//! Canonical per-layer order (identical in both implementations):
//! transform sampling (crop → flip → anchor/scale/rotate inverse-map
//! bilinear, clamp-to-edge) → transition geometry (Wipe reveal, Blur
//! taps; Slide/Push/Zoom/CrossDissolve/Fade fold into the effective
//! transform/opacity on the Rust side, shared by both paths) →
//! `grade_pixel` → 3D LUT trilinear (values quantized to 8-bit in
//! both paths) → chroma alpha + despill → mask alpha → corner-radius
//! alpha → drop shadow (9-tap box blur of the layer alpha silhouette,
//! source-over under the layer) → CSS separable blend over the
//! destination. Scopes binning is canonical in
//! `vicut_engine_api::Scopes::accumulate_bgra`.
//!
//! `device.poll(PollType::Wait)` blocks by design and is only ever
//! called from the caller's worker thread (desktop background
//! executor) — never from a GPUI `render()`.

mod reference;
mod scopes;
mod shaders;
mod wgpu_compositor;

#[cfg(test)]
mod tests;

pub use reference::ReferenceCompositor;
pub use scopes::compute_scopes;
pub use wgpu_compositor::WgpuCompositor;

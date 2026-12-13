# VICUT Desktop

Built with [GPUI](https://www.gpui.rs).

> [!NOTE]
> Very early, but now a real editor shell: open/save the shared project
> format, import media, drive the timeline/preview, and export the same render
> plan/EDL the web client produces. Pixel decoding (FFmpeg) is still pending;
> the document + plan model is shared and verified.

## Running

Rust is pinned in `.prototools` at the repo root (`proto use` installs it).

```sh
cargo run -p vicut-desktop             # dev
cargo check -p vicut-desktop           # check
cargo build --release -p vicut-desktop # release
```

The desktop crate is `vicut-desktop`. Project compatibility is checked in
`scripts/verify-desktop26.mjs` (shared envelope/version, web import path).

The first build compiles GPUI from source and takes a while. The root `Cargo.lock` is committed.

## Platform requirements

- **macOS**: Xcode command line tools (Metal renderer).
- **Windows**: no extra dependencies (Win32 + DirectWrite).
- **Linux**: renders via Vulkan (Blade), windows via Wayland or X11 (both enabled by default). System packages (Debian/Ubuntu names): `libvulkan1` + working Vulkan drivers, `libwayland-dev`, `libx11-xcb-dev`, `libxkbcommon-x11-dev`, `libfontconfig-dev`, plus a C toolchain and `cmake`.
- **WSL2/WSLg**: uses XWayland automatically when available. GPUI 0.2.2 requires `xdg_wm_base` v2–5, while WSLg advertises v1.

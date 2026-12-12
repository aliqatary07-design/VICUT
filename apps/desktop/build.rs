//! Embed the VICUT icon and Windows version metadata into
//! `vicut-desktop.exe` (ProductName / FileDescription / FileVersion).
//! The `winresource` build dependency is target-gated to Windows, and
//! this block compiles out entirely elsewhere, so non-Windows builds
//! (and `cargo check` on dev machines without rc.exe) never break.

fn main() {
    println!("cargo:rerun-if-changed=assets/vicut.ico");
    println!("cargo:rerun-if-changed=build.rs");

    #[cfg(windows)]
    {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("assets/vicut.ico")
            .set("ProductName", "VICUT")
            .set("FileDescription", "VICUT Video Editor")
            .set("FileVersion", "1.0.0")
            .set("ProductVersion", "1.0.0")
            .set("CompanyName", "VICUT");
        res.compile()
            .expect("failed to embed Windows resources (icon/version info) into vicut-desktop.exe");
    }
}

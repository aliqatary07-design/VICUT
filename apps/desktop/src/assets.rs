use std::borrow::Cow;

use gpui::{AssetSource, Result, SharedString};

/// Embedded UI assets for the desktop app: SVG icons compiled into the
/// binary so the editor never depends on files next to the executable.
pub(crate) struct VicutAssets;

/// Every icon file, keyed by file name under the `icons/` asset directory.
/// Paths passed to [`AssetSource::load`] are `icons/<file>`.
const ICONS: &[(&str, &[u8])] = &[
    ("undo.svg", include_bytes!("../assets/icons/undo.svg")),
    ("redo.svg", include_bytes!("../assets/icons/redo.svg")),
    ("play.svg", include_bytes!("../assets/icons/play.svg")),
    ("pause.svg", include_bytes!("../assets/icons/pause.svg")),
    (
        "skip-start.svg",
        include_bytes!("../assets/icons/skip-start.svg"),
    ),
    (
        "skip-end.svg",
        include_bytes!("../assets/icons/skip-end.svg"),
    ),
    (
        "step-back.svg",
        include_bytes!("../assets/icons/step-back.svg"),
    ),
    (
        "step-forward.svg",
        include_bytes!("../assets/icons/step-forward.svg"),
    ),
    ("split.svg", include_bytes!("../assets/icons/split.svg")),
    ("delete.svg", include_bytes!("../assets/icons/delete.svg")),
    (
        "duplicate.svg",
        include_bytes!("../assets/icons/duplicate.svg"),
    ),
    ("snap.svg", include_bytes!("../assets/icons/snap.svg")),
    ("link.svg", include_bytes!("../assets/icons/link.svg")),
    ("zoom-in.svg", include_bytes!("../assets/icons/zoom-in.svg")),
    (
        "zoom-out.svg",
        include_bytes!("../assets/icons/zoom-out.svg"),
    ),
    ("fit.svg", include_bytes!("../assets/icons/fit.svg")),
    (
        "settings.svg",
        include_bytes!("../assets/icons/settings.svg"),
    ),
    ("export.svg", include_bytes!("../assets/icons/export.svg")),
    ("media.svg", include_bytes!("../assets/icons/media.svg")),
    ("audio.svg", include_bytes!("../assets/icons/audio.svg")),
    ("text.svg", include_bytes!("../assets/icons/text.svg")),
    ("effects.svg", include_bytes!("../assets/icons/effects.svg")),
    (
        "transitions.svg",
        include_bytes!("../assets/icons/transitions.svg"),
    ),
    (
        "captions.svg",
        include_bytes!("../assets/icons/captions.svg"),
    ),
    ("search.svg", include_bytes!("../assets/icons/search.svg")),
    ("more.svg", include_bytes!("../assets/icons/more.svg")),
    (
        "chevron-down.svg",
        include_bytes!("../assets/icons/chevron-down.svg"),
    ),
    (
        "chevron-right.svg",
        include_bytes!("../assets/icons/chevron-right.svg"),
    ),
    ("close.svg", include_bytes!("../assets/icons/close.svg")),
    ("plus.svg", include_bytes!("../assets/icons/plus.svg")),
    ("lock.svg", include_bytes!("../assets/icons/lock.svg")),
    ("eye.svg", include_bytes!("../assets/icons/eye.svg")),
    ("eye-off.svg", include_bytes!("../assets/icons/eye-off.svg")),
    ("volume.svg", include_bytes!("../assets/icons/volume.svg")),
    ("loop.svg", include_bytes!("../assets/icons/loop.svg")),
    (
        "fullscreen.svg",
        include_bytes!("../assets/icons/fullscreen.svg"),
    ),
    ("grid.svg", include_bytes!("../assets/icons/grid.svg")),
    ("list.svg", include_bytes!("../assets/icons/list.svg")),
    (
        "folder-open.svg",
        include_bytes!("../assets/icons/folder-open.svg"),
    ),
    ("home.svg", include_bytes!("../assets/icons/home.svg")),
    ("import.svg", include_bytes!("../assets/icons/import.svg")),
];

const BRAND_MAIN_ICON: &[u8] = include_bytes!("../assets/marks/vicut-main-icon.png");

impl AssetSource for VicutAssets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        if path == "marks/vicut-main-icon.png" {
            return Ok(Some(Cow::Borrowed(BRAND_MAIN_ICON)));
        }
        let Some(name) = path.strip_prefix("icons/") else {
            return Ok(None);
        };
        Ok(ICONS
            .iter()
            .copied()
            .find(|(file, _)| *file == name)
            .map(|(_, bytes)| Cow::Borrowed(bytes)))
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        if path != "icons" && path != "icons/" {
            return Ok(Vec::new());
        }
        Ok(ICONS
            .iter()
            .map(|(file, _)| SharedString::new_static(*file))
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::AssetSource;

    #[test]
    fn loads_every_icon_by_asset_path() {
        for &(file, bytes) in ICONS {
            let path = format!("icons/{file}");
            let loaded = VicutAssets.load(&path).expect("asset load is infallible");
            let loaded = loaded.expect("registered icon resolves");
            assert_eq!(&*loaded, bytes);
        }
    }

    #[test]
    fn misses_unknown_paths() {
        assert!(
            VicutAssets
                .load("icons/missing.svg")
                .expect("infallible")
                .is_none()
        );
        assert!(VicutAssets.load("undo.svg").expect("infallible").is_none());
        assert!(
            VicutAssets
                .load("fonts/inter.ttf")
                .expect("infallible")
                .is_none()
        );
    }

    #[test]
    fn lists_only_the_icons_directory() {
        let icons = VicutAssets.list("icons").expect("infallible");
        assert_eq!(icons.len(), ICONS.len());
        assert!(icons.iter().any(|name| name.as_str() == "play.svg"));
        assert!(VicutAssets.list("fonts").expect("infallible").is_empty());
    }
}

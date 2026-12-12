//! Phase 3 (V2) — shortcut presets + command-palette fuzzy matching.
//!
//! Pure data/logic: the desktop binds the active preset's keystrokes
//! through GPUI `cx.bind_keys` and renders the palette from
//! [`fuzzy_filter`]. Keeping the tables here makes conflict detection
//! and preset parity unit-testable without a UI.

/// Keyboard-layout preset the user edits under.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ShortcutPreset {
    #[default]
    Vicut,
    Premiere,
    DaVinci,
    CapCut,
}

impl ShortcutPreset {
    /// Every preset, Vicut (the native default) first.
    pub const ALL: [ShortcutPreset; 4] = [
        ShortcutPreset::Vicut,
        ShortcutPreset::Premiere,
        ShortcutPreset::DaVinci,
        ShortcutPreset::CapCut,
    ];

    /// Stable settings code.
    #[must_use]
    pub fn code(self) -> &'static str {
        match self {
            ShortcutPreset::Vicut => "vicut",
            ShortcutPreset::Premiere => "premiere",
            ShortcutPreset::DaVinci => "davinci",
            ShortcutPreset::CapCut => "capcut",
        }
    }

    /// Parse a settings code; unknown codes fall back to Vicut.
    #[must_use]
    pub fn from_code(code: &str) -> ShortcutPreset {
        match code.trim().to_ascii_lowercase().as_str() {
            "premiere" => ShortcutPreset::Premiere,
            "davinci" => ShortcutPreset::DaVinci,
            "capcut" => ShortcutPreset::CapCut,
            _ => ShortcutPreset::Vicut,
        }
    }
}

/// One preset binding: action id (stable, palette-searchable), the
/// GPUI keystroke string (`"secondary-k"`, `"space"`, …) and the
/// human label shown in the palette.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ShortcutBinding {
    pub action: &'static str,
    pub keys: &'static str,
    pub label: &'static str,
}

/// The binding table for a preset. Shared conventions first; each
/// preset overrides the handful of keys editors disagree on.
#[must_use]
pub fn preset_bindings(preset: ShortcutPreset) -> Vec<ShortcutBinding> {
    // NOTE: Premiere's literal cut key is Ctrl+K, which Phase 3 fixes
    // as the command palette in every preset — so Premiere's split row
    // takes its `C` cut key here and razor takes `B`. The table stays
    // conflict-free by construction (see `preset_conflicts`).
    let (play, split, razor, select, ripple_delete, duplicate) = match preset {
        ShortcutPreset::Vicut => ("space", "s", "b", "v", "shift-backspace", "secondary-d"),
        ShortcutPreset::Premiere => ("space", "c", "b", "v", "shift-delete", "secondary-d"),
        ShortcutPreset::DaVinci => ("space", ",", "t", "a", "shift-backspace", "secondary-d"),
        ShortcutPreset::CapCut => ("space", "s", "b", "v", "shift-backspace", "secondary-d"),
    };
    vec![
        ShortcutBinding {
            action: "play_pause",
            keys: play,
            label: "Play / Pause",
        },
        ShortcutBinding {
            action: "split_at_playhead",
            keys: split,
            label: "Split at Playhead",
        },
        ShortcutBinding {
            action: "tool_select",
            keys: select,
            label: "Selection Tool",
        },
        ShortcutBinding {
            action: "tool_razor",
            keys: razor,
            label: "Razor Tool",
        },
        ShortcutBinding {
            action: "delete_selected",
            keys: "backspace",
            label: "Delete Selected",
        },
        ShortcutBinding {
            action: "ripple_delete",
            keys: ripple_delete,
            label: "Ripple Delete",
        },
        ShortcutBinding {
            action: "duplicate_clip",
            keys: duplicate,
            label: "Duplicate Clip",
        },
        ShortcutBinding {
            action: "undo",
            keys: "secondary-z",
            label: "Undo",
        },
        ShortcutBinding {
            action: "redo",
            keys: "secondary-shift-z",
            label: "Redo",
        },
        ShortcutBinding {
            action: "command_palette",
            keys: "secondary-k",
            label: "Command Palette",
        },
        ShortcutBinding {
            action: "add_marker",
            keys: "m",
            label: "Add Marker",
        },
        ShortcutBinding {
            action: "next_marker",
            keys: "shift-m",
            label: "Next Marker",
        },
        ShortcutBinding {
            action: "prev_marker",
            keys: "alt-shift-m",
            label: "Previous Marker",
        },
        ShortcutBinding {
            action: "zoom_in",
            keys: "secondary-=",
            label: "Zoom In",
        },
        ShortcutBinding {
            action: "zoom_out",
            keys: "secondary--",
            label: "Zoom Out",
        },
        ShortcutBinding {
            action: "toggle_snap",
            keys: "n",
            label: "Toggle Snapping",
        },
        ShortcutBinding {
            action: "link_selection",
            keys: "secondary-l",
            label: "Link Clips",
        },
        ShortcutBinding {
            action: "unlink_selection",
            keys: "secondary-shift-l",
            label: "Unlink Clips",
        },
    ]
}

/// Duplicate-key report for a preset table: one string per key bound
/// to more than one action. Shipped tables are conflict-free (empty).
#[must_use]
pub fn preset_conflicts(preset: ShortcutPreset) -> Vec<String> {
    let bindings = preset_bindings(preset);
    let mut conflicts = Vec::new();
    for (i, a) in bindings.iter().enumerate() {
        for b in bindings.iter().skip(i + 1) {
            if a.keys == b.keys {
                conflicts.push(format!(
                    "key '{}' is bound to both '{}' and '{}'",
                    a.keys, a.action, b.action
                ));
            }
        }
    }
    conflicts
}

/// Case-insensitive subsequence fuzzy score for the command palette.
///
/// Returns `-1` when `query` is not a subsequence of `candidate`
/// (empty query matches everything with score `0`). Scoring rewards
/// word-boundary matches (after space/`-`/`_` or a camelCase hump)
/// and consecutive runs, so "dc" ranks "Duplicate Clip" above
/// "add clip ending".
#[must_use]
pub fn fuzzy_score(query: &str, candidate: &str) -> i32 {
    if query.is_empty() {
        return 0;
    }
    let q: Vec<char> = query.chars().collect();
    let c: Vec<char> = candidate.chars().collect();
    let mut score: i32 = 0;
    let mut qi = 0usize;
    let mut prev_matched = false;
    for (ci, ch) in c.iter().enumerate() {
        if qi >= q.len() {
            break;
        }
        if ch.eq_ignore_ascii_case(&q[qi]) {
            score += 1;
            let boundary = ci == 0
                || matches!(c[ci - 1], ' ' | '-' | '_' | '/')
                || (c[ci - 1].is_lowercase() && ch.is_uppercase());
            if boundary {
                score += 3;
            }
            if prev_matched {
                score += 2;
            }
            prev_matched = true;
            qi += 1;
        } else {
            prev_matched = false;
        }
    }
    if qi == q.len() { score } else { -1 }
}

/// Filter + rank `candidates` for `query`, best first (stable for
/// equal scores, preserving input order).
#[must_use]
pub fn fuzzy_filter<'a>(query: &str, candidates: &[&'a str]) -> Vec<(&'a str, i32)> {
    let mut hits: Vec<(&str, i32)> = candidates
        .iter()
        .filter_map(|c| {
            let s = fuzzy_score(query, c);
            if s >= 0 { Some((*c, s)) } else { None }
        })
        .collect();
    hits.sort_by(|a, b| b.1.cmp(&a.1));
    hits
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preset_codes_round_trip_and_fall_back() {
        for preset in ShortcutPreset::ALL {
            assert_eq!(ShortcutPreset::from_code(preset.code()), preset);
        }
        assert_eq!(
            ShortcutPreset::from_code("premiere"),
            ShortcutPreset::Premiere
        );
        assert_eq!(ShortcutPreset::from_code("unknown"), ShortcutPreset::Vicut);
        assert_eq!(ShortcutPreset::default(), ShortcutPreset::Vicut);
    }

    #[test]
    fn shipped_presets_have_no_key_conflicts() {
        for preset in ShortcutPreset::ALL {
            let conflicts = preset_conflicts(preset);
            assert!(conflicts.is_empty(), "{preset:?}: {conflicts:?}");
            // Command palette is Ctrl+K in every preset (directive).
            let palette = preset_bindings(preset)
                .into_iter()
                .find(|b| b.action == "command_palette")
                .expect("palette binding present");
            assert_eq!(palette.keys, "secondary-k");
        }
    }

    #[test]
    fn fuzzy_subsequence_and_boundaries() {
        assert!(fuzzy_score("dc", "Duplicate Clip") >= 0);
        assert!(fuzzy_score("DC", "duplicate clip") >= 0);
        assert_eq!(fuzzy_score("xyz", "Duplicate Clip"), -1);
        assert_eq!(fuzzy_score("", "anything"), 0);
        // Word-boundary hit outranks a mid-word hit ("dc": initial D
        // is a boundary in "Duplicate Clip"; both hits are mid-word
        // runs in "adduce").
        let boundary = fuzzy_score("dc", "Duplicate Clip");
        let midword = fuzzy_score("dc", "adduce");
        assert!(boundary > midword, "{boundary} vs {midword}");
        // CamelCase hump counts as a boundary.
        assert!(fuzzy_score("rp", "RippleDelete") > fuzzy_score("rp", "sharpener"));
    }

    #[test]
    fn fuzzy_filter_ranks_best_first() {
        let hits = fuzzy_filter("del", &["Add Marker", "Delete Selected", "Ripple Delete"]);
        assert_eq!(hits.first().map(|h| h.0), Some("Delete Selected"));
        assert!(hits.iter().all(|h| h.1 >= 0));
        assert!(fuzzy_filter("zzz", &["Play"]).is_empty());
        assert_eq!(fuzzy_filter("", &["Play", "Pause"]).len(), 2);
    }
}

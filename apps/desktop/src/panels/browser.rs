//! Media library panel: a 48 px icon rail (Media, Audio, Text, Transitions,
//! Effects, Captions) beside the asset panel, with search, grid/list views
//! and per-section empty states.
//!
//! The bin persists with the project file (see `desktopAssets` in
//! `project_file`): clips keep referring to asset ids, so removing an asset
//! - or a file going missing on disk - leaves a loud Missing link (relink
//! flow) instead of silently retiming anything.

use std::rc::Rc;

use gpui::{
    AnyElement, App, ClickEvent, Context, ElementId, Entity, Focusable, FontWeight, Hsla,
    MouseButton, ObjectFit, SharedString, Subscription, Window, div, img, prelude::*, px,
};
use vicut_core::{CaptionCue, ColorGrade, TransitionType};

use crate::components::{
    Badge, BadgeVariant, Button, ButtonSize, EmptyState, Icon, IconButton, IconName, Label,
    TextInput, tooltip,
};
use crate::dialogs;
use crate::editor::{EditorState, TextPresetKind};
use crate::media::{DesktopAsset, MediaKind};
use crate::theme::{ActiveTheme, Radii, SemanticColors};

/// Ticks per second in the core time base (display formatting only).
const TICKS_PER_SECOND: f64 = 120_000.0;

/// Rail sections. Media/Text/Transitions/Effects/Audio map onto the
/// editor's `left_tab` (0 Media, 1 Text, 2 Transitions, 3 Effects, 4 Audio);
/// Captions has no editor tab yet and stays a local Browser section.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum BrowserSection {
    Media,
    Audio,
    Text,
    Transitions,
    Effects,
    Captions,
}

impl BrowserSection {
    const ALL: [Self; 6] = [
        Self::Media,
        Self::Audio,
        Self::Text,
        Self::Transitions,
        Self::Effects,
        Self::Captions,
    ];

    fn from_left_tab(tab: usize) -> Self {
        match tab {
            1 => Self::Text,
            2 => Self::Transitions,
            3 => Self::Effects,
            4 => Self::Audio,
            _ => Self::Media,
        }
    }

    fn left_tab(self) -> Option<usize> {
        match self {
            Self::Media => Some(0),
            Self::Text => Some(1),
            Self::Transitions => Some(2),
            Self::Effects => Some(3),
            Self::Audio => Some(4),
            Self::Captions => None,
        }
    }

    fn title(self) -> &'static str {
        match self {
            Self::Media => "Media",
            Self::Audio => "Audio",
            Self::Text => "Text",
            Self::Transitions => "Transitions",
            Self::Effects => "Effects",
            Self::Captions => "Captions",
        }
    }

    fn icon(self) -> IconName {
        match self {
            Self::Media => IconName::Media,
            Self::Audio => IconName::Audio,
            Self::Text => IconName::Text,
            Self::Transitions => IconName::Transitions,
            Self::Effects => IconName::Effects,
            Self::Captions => IconName::Captions,
        }
    }
}

pub(crate) struct Browser {
    editor: Entity<EditorState>,
    _subscription: Subscription,
    /// Local search field; filters the active section live.
    search_input: Entity<TextInput>,
    _search_subscription: Subscription,
    /// Active rail section (synced from `editor.left_tab` when it changes).
    section: BrowserSection,
    /// Last `left_tab` observed, so external changes re-sync `section`
    /// without overriding the local-only Captions section.
    last_left_tab: usize,
    /// Focus watchers for the search field: they set/reset
    /// `editor.text_input_focused` so global editing shortcuts stand down
    /// while typing (same contract as the editor's own text inputs).
    focus_in_subscription: Option<Subscription>,
    focus_out_subscription: Option<Subscription>,
}

impl Browser {
    pub(crate) fn new(editor: Entity<EditorState>, cx: &mut Context<Self>) -> Self {
        let subscription = cx.observe(&editor, |_, _, cx| cx.notify());
        let search_input: Entity<TextInput> = cx.new(|cx| TextInput::new(cx, "Search"));
        let cancel_target = search_input.clone();
        search_input.update(cx, |input, _cx| {
            input.set_handlers(
                Rc::new(|_: &str, _: &mut App| {}),
                Rc::new(move |cx: &mut App| {
                    cancel_target.update(cx, |input, cx| input.set_content("", cx));
                }),
            );
        });
        let search_subscription = cx.observe(&search_input, |_, _, cx| cx.notify());
        let last_left_tab = editor.read(cx).left_tab;
        Self {
            editor,
            _subscription: subscription,
            search_input,
            _search_subscription: search_subscription,
            section: BrowserSection::from_left_tab(last_left_tab),
            last_left_tab,
            focus_in_subscription: None,
            focus_out_subscription: None,
        }
    }

    fn select_section(&mut self, section: BrowserSection, cx: &mut Context<Self>) {
        self.section = section;
        if let Some(tab) = section.left_tab() {
            self.last_left_tab = tab;
            self.editor.update(cx, |editor, cx| {
                editor.left_tab = tab;
                cx.notify();
            });
        }
        cx.notify();
    }

    /// Persist the media view mode through the existing settings API
    /// (`AppSettings::save`, same pattern as the scopes/safe-area toggles).
    fn set_view(&mut self, view: &'static str, cx: &mut Context<Self>) {
        self.editor.update(cx, |editor, cx| {
            editor.settings.browser_view = view.to_string();
            if !editor.settings.save() {
                editor.status = "Settings could not be saved to disk.".to_string();
            }
            cx.notify();
        });
    }

    /// Persist the rail visibility. Nothing outside the Browser reads
    /// `left_rail_open` today, so collapsing stays local to this panel.
    fn toggle_rail(&mut self, cx: &mut Context<Self>) {
        self.editor.update(cx, |editor, cx| {
            editor.settings.left_rail_open = !editor.settings.left_rail_open;
            if !editor.settings.save() {
                editor.status = "Settings could not be saved to disk.".to_string();
            }
            cx.notify();
        });
    }

    /// Register the search field's focus watchers exactly once. Focus moves
    /// are only observable through window focus listeners in GPUI 0.2.2.
    fn ensure_focus_watch(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.focus_in_subscription.is_some() && self.focus_out_subscription.is_some() {
            return;
        }
        let handle = self.search_input.read(cx).focus_handle(cx);

        let focus_in = cx.on_focus_in(&handle, window, |this, _window, cx| {
            this.editor.update(cx, |editor, cx| {
                editor.text_input_focused = true;
                cx.notify();
            });
        });
        let focus_out = cx.on_focus_out(&handle, window, |this, _event, window, cx| {
            // Focus moving to one of the editor's own text inputs keeps the
            // flag (their focus path owns it); anything else clears it.
            let focused = window.focused(cx);
            let editor_input_focused = focused.is_some_and(|focused| {
                let editor = this.editor.read(cx);
                [
                    editor.project_name_input(),
                    editor.marker_label_input(),
                    editor.text_clip_input(),
                    editor.palette_input(),
                    editor.scrub_input(),
                ]
                .into_iter()
                .any(|input| input.read(cx).focus_handle(cx) == focused)
            });
            if !editor_input_focused {
                this.editor.update(cx, |editor, cx| {
                    editor.text_input_focused = false;
                    cx.notify();
                });
            }
        });

        self.focus_in_subscription = Some(focus_in);
        self.focus_out_subscription = Some(focus_out);
    }
}

// -- shared formatting / badges ------------------------------------------------

fn format_bytes(bytes: u64) -> String {
    const UNITS: &[&str] = &["B", "KB", "MB", "GB"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit + 1 < UNITS.len() {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{} {}", bytes, UNITS[unit])
    } else {
        format!("{value:.1} {}", UNITS[unit])
    }
}

/// Probe-aware metadata line: mime · size · WxH · fps · duration (fields
/// appear only once the background probe has measured them).
fn asset_meta(asset: &DesktopAsset) -> String {
    let mut parts = vec![asset.mime_type.clone(), format_bytes(asset.size_bytes)];
    if let (Some(width), Some(height)) = (asset.width, asset.height) {
        parts.push(format!("{width}×{height}"));
        if let (Some(num), Some(den)) = (asset.fps_num, asset.fps_den)
            && den > 0
        {
            parts.push(format!("{:.2} fps", f64::from(num) / f64::from(den)));
        }
    }
    if asset.duration_ticks > 0 {
        parts.push(format!(
            "{:.1}s",
            asset.duration_ticks as f64 / TICKS_PER_SECOND
        ));
    }
    parts.join(" · ")
}

fn format_duration(ticks: i64) -> String {
    let total = ticks.max(0) as f64 / TICKS_PER_SECOND;
    let hours = (total / 3600.0).floor() as u64;
    let minutes = ((total - hours as f64 * 3600.0) / 60.0).floor() as u64;
    let seconds = total - hours as f64 * 3600.0 - minutes as f64 * 60.0;
    if hours > 0 {
        format!("{hours}:{minutes:02}:{seconds:04.1}")
    } else if minutes > 0 {
        format!("{minutes}:{seconds:04.1}")
    } else {
        format!("{seconds:.1}s")
    }
}

fn matches_query(text: &str, query: &str) -> bool {
    query.is_empty() || text.to_lowercase().contains(query)
}

fn kind_badge(kind: MediaKind) -> Badge {
    match kind {
        MediaKind::Video => Badge::new("video"),
        MediaKind::Image => Badge::new("image").variant(BadgeVariant::Secondary),
        MediaKind::Audio => Badge::new("audio").variant(BadgeVariant::Outline),
    }
}

fn asset_kind_icon(kind: MediaKind) -> IconName {
    match kind {
        MediaKind::Video | MediaKind::Image => IconName::Media,
        MediaKind::Audio => IconName::Audio,
    }
}

fn asset_kind_color(kind: MediaKind, colors: SemanticColors) -> Hsla {
    match kind {
        MediaKind::Video => colors.clip_video,
        MediaKind::Image => colors.info,
        MediaKind::Audio => colors.clip_audio,
    }
}

/// A/V assets whose probe has not landed yet (duration 0, not missing):
/// placing now would bake the 5s placeholder into the clip, so Place stays
/// disabled until the real duration arrives.
fn is_probing(asset: &DesktopAsset) -> bool {
    asset.kind != MediaKind::Image && asset.duration_ticks == 0 && !asset.missing
}

fn asset_badges(asset: &DesktopAsset) -> Vec<AnyElement> {
    let mut badges = Vec::new();
    if asset.missing {
        badges.push(
            Badge::new("Missing")
                .variant(BadgeVariant::Destructive)
                .into_any_element(),
        );
    }
    if is_probing(asset) {
        badges.push(
            Badge::new("Probing…")
                .variant(BadgeVariant::Secondary)
                .into_any_element(),
        );
    }
    badges
}

fn relink_button(
    asset: &DesktopAsset,
    index: usize,
    editor: &Entity<EditorState>,
) -> Option<AnyElement> {
    if !asset.missing {
        return None;
    }
    let relink_editor = editor.clone();
    let relink_id = asset.id.clone();
    Some(
        Button::new(("browser-relink", index), "Relink…")
            .size(ButtonSize::XSmall)
            .on_click(move |_: &ClickEvent, _, cx| {
                dialogs::relink_asset_dialog(relink_editor.clone(), relink_id.clone(), cx);
            })
            .into_any_element(),
    )
}

/// Place / remove icon actions shared by tiles and rows. Behavior matches
/// the previous text buttons: place reports errors on the status line,
/// remove drops the bin entry (clips keep a Missing link).
fn asset_actions(
    asset: &DesktopAsset,
    index: usize,
    editor: &Entity<EditorState>,
) -> (AnyElement, AnyElement) {
    let place_editor = editor.clone();
    let place_id = asset.id.clone();
    let remove_editor = editor.clone();
    let remove_id = asset.id.clone();

    let place = IconButton::new(
        ("browser-place", index),
        IconName::Plus,
        "Place on timeline",
    )
    .disabled(is_probing(asset))
    .on_click(move |_: &ClickEvent, _, cx| {
        let id = place_id.clone();
        place_editor.update(cx, |editor, cx| {
            if let Err(message) = editor.add_clip_for_asset(&id) {
                editor.status = message;
            }
            cx.notify();
        });
    })
    .into_any_element();

    let remove = IconButton::new(
        ("browser-remove", index),
        IconName::Delete,
        "Remove from bin",
    )
    .on_click(move |_: &ClickEvent, _, cx| {
        let id = remove_id.clone();
        remove_editor.update(cx, |editor, cx| {
            editor.remove_asset(&id);
            cx.notify();
        });
    })
    .into_any_element();

    (place, remove)
}

fn icon_with_tooltip(
    id: impl Into<ElementId>,
    label: &'static str,
    button: IconButton,
) -> impl IntoElement {
    div().id(id).tooltip(tooltip(label)).child(button)
}

// -- media / audio sections ----------------------------------------------------

fn media_tile(
    asset: &DesktopAsset,
    index: usize,
    colors: SemanticColors,
    radii: Radii,
    editor: &Entity<EditorState>,
) -> AnyElement {
    let group = SharedString::from(format!("media-tile-{index}"));
    let (place, remove) = asset_actions(asset, index, editor);

    let thumb = match &asset.thumbnail {
        Some(image) => img(image.clone())
            .object_fit(ObjectFit::Cover)
            .w_full()
            .h_full()
            .into_any_element(),
        None => div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .child(
                Icon::new(asset_kind_icon(asset.kind))
                    .size(22.0)
                    .color(asset_kind_color(asset.kind, colors)),
            )
            .into_any_element(),
    };

    div()
        .flex()
        .flex_col()
        .flex_basis(px(92.0))
        .flex_grow()
        .flex_shrink()
        .min_w(px(88.0))
        .rounded(radii.md)
        .border_1()
        .border_color(colors.border)
        .bg(colors.panel_elevated)
        .overflow_hidden()
        .group(group.clone())
        .hover(move |style| style.border_color(colors.primary))
        .child(
            div()
                .relative()
                .w_full()
                .h(px(64.0))
                .flex_none()
                .overflow_hidden()
                .bg(colors.muted)
                .child(thumb)
                .when(asset.duration_ticks > 0, |this| {
                    this.child(
                        div().absolute().bottom(px(4.0)).right(px(4.0)).child(
                            Badge::new(format_duration(asset.duration_ticks))
                                .variant(BadgeVariant::Secondary),
                        ),
                    )
                })
                // Hover-reveal action overlay; the buttons are only
                // clickable once the scrim is visible under the pointer.
                .child(
                    div()
                        .absolute()
                        .top(px(0.0))
                        .left(px(0.0))
                        .size_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .gap_2()
                        .bg(colors.overlay_scrim)
                        .opacity(0.0)
                        .group_hover(group, |style| style.opacity(1.0))
                        .child(place)
                        .child(remove),
                ),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .gap_1()
                .p_2()
                .min_w_0()
                .child(
                    div()
                        .truncate()
                        .text_size(px(11.0))
                        .text_color(colors.foreground)
                        .child(asset.name.clone()),
                )
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap_1()
                        .children(asset_badges(asset)),
                )
                .when_some(relink_button(asset, index, editor), |this, button| {
                    this.child(button)
                }),
        )
        .into_any_element()
}

fn asset_thumb(
    asset: &DesktopAsset,
    colors: SemanticColors,
    radii: Radii,
    width: f32,
    height: f32,
) -> AnyElement {
    div()
        .flex_none()
        .w(px(width))
        .h(px(height))
        .rounded(radii.xs)
        .overflow_hidden()
        .bg(colors.muted)
        .flex()
        .items_center()
        .justify_center()
        .child(match &asset.thumbnail {
            Some(image) => img(image.clone())
                .object_fit(ObjectFit::Cover)
                .w_full()
                .h_full()
                .into_any_element(),
            None => Icon::new(asset_kind_icon(asset.kind))
                .size(14.0)
                .color(asset_kind_color(asset.kind, colors))
                .into_any_element(),
        })
        .into_any_element()
}

fn asset_name_block(asset: &DesktopAsset, colors: SemanticColors) -> AnyElement {
    div()
        .flex_1()
        .min_w_0()
        .overflow_hidden()
        .child(
            div()
                .truncate()
                .text_size(px(11.0))
                .text_color(colors.foreground)
                .child(asset.name.clone()),
        )
        .child(
            div()
                .truncate()
                .text_size(px(9.0))
                .text_color(colors.muted_foreground)
                .child(asset_meta(asset)),
        )
        .into_any_element()
}

fn media_row(
    asset: &DesktopAsset,
    index: usize,
    colors: SemanticColors,
    radii: Radii,
    editor: &Entity<EditorState>,
) -> AnyElement {
    let (place, remove) = asset_actions(asset, index, editor);
    div()
        .flex()
        .items_center()
        .gap_2()
        .px_2()
        .py_1()
        .rounded(radii.sm)
        .border_1()
        .border_color(colors.border)
        .bg(colors.card)
        .hover(move |style| style.border_color(colors.primary))
        .child(asset_thumb(asset, colors, radii, 48.0, 28.0))
        .child(asset_name_block(asset, colors))
        .child(kind_badge(asset.kind))
        .children(asset_badges(asset))
        .when_some(relink_button(asset, index, editor), |this, button| {
            this.child(button)
        })
        .child(place)
        .child(remove)
        .into_any_element()
}

/// Waveform-forward indicator for audio rows: peak bars when the decoder
/// produced them, the Audio icon otherwise.
fn waveform_indicator(asset: &DesktopAsset, colors: SemanticColors, radii: Radii) -> AnyElement {
    let inner = match &asset.waveform {
        Some(peaks) if !peaks.is_empty() => {
            let bars = 12usize;
            let step = (peaks.len() / bars).max(1);
            div()
                .flex()
                .items_end()
                .gap(px(1.0))
                .h(px(20.0))
                .children(peaks.iter().step_by(step).take(bars).map(|peak| {
                    let height = (2.0 + peak.clamp(0.0, 1.0) * 18.0).max(2.0);
                    div()
                        .w(px(2.0))
                        .h(px(height))
                        .rounded(px(1.0))
                        .bg(colors.clip_audio)
                }))
                .into_any_element()
        }
        _ => Icon::new(IconName::Audio)
            .size(16.0)
            .color(colors.clip_audio)
            .into_any_element(),
    };
    div()
        .flex_none()
        .w(px(48.0))
        .h(px(28.0))
        .rounded(radii.xs)
        .overflow_hidden()
        .bg(colors.muted)
        .flex()
        .items_center()
        .justify_center()
        .child(inner)
        .into_any_element()
}

fn audio_row(
    asset: &DesktopAsset,
    index: usize,
    colors: SemanticColors,
    radii: Radii,
    editor: &Entity<EditorState>,
) -> AnyElement {
    let (place, remove) = asset_actions(asset, index, editor);
    div()
        .flex()
        .items_center()
        .gap_2()
        .px_2()
        .py_1()
        .rounded(radii.sm)
        .border_1()
        .border_color(colors.border)
        .bg(colors.card)
        .hover(move |style| style.border_color(colors.primary))
        .child(waveform_indicator(asset, colors, radii))
        .child(asset_name_block(asset, colors))
        .when(asset.duration_ticks > 0, |this| {
            this.child(
                Badge::new(format_duration(asset.duration_ticks)).variant(BadgeVariant::Secondary),
            )
        })
        .children(asset_badges(asset))
        .when_some(relink_button(asset, index, editor), |this, button| {
            this.child(button)
        })
        .child(place)
        .child(remove)
        .into_any_element()
}

fn media_section(
    assets: &[DesktopAsset],
    query: &str,
    grid: bool,
    colors: SemanticColors,
    radii: Radii,
    editor: &Entity<EditorState>,
) -> AnyElement {
    let filtered: Vec<&DesktopAsset> = assets
        .iter()
        .filter(|asset| matches_query(&asset.name, query))
        .collect();
    if filtered.is_empty() {
        return asset_empty(
            "media",
            IconName::Media,
            "Import files to begin. Clips placed from the bin appear on the timeline.",
            query,
            Some(editor),
            colors,
        );
    }
    if grid {
        div()
            .flex()
            .flex_wrap()
            .gap_2()
            .p_2()
            .children(
                filtered
                    .iter()
                    .enumerate()
                    .map(|(index, asset)| media_tile(*asset, index, colors, radii, editor)),
            )
            .into_any_element()
    } else {
        div()
            .flex()
            .flex_col()
            .gap_1()
            .p_2()
            .children(
                filtered
                    .iter()
                    .enumerate()
                    .map(|(index, asset)| media_row(*asset, index, colors, radii, editor)),
            )
            .into_any_element()
    }
}

fn audio_section(
    assets: &[DesktopAsset],
    query: &str,
    colors: SemanticColors,
    radii: Radii,
    editor: &Entity<EditorState>,
) -> AnyElement {
    let filtered: Vec<&DesktopAsset> = assets
        .iter()
        .filter(|asset| asset.kind == MediaKind::Audio && matches_query(&asset.name, query))
        .collect();
    if filtered.is_empty() {
        return asset_empty(
            "audio",
            IconName::Audio,
            "Import audio files to place them on the timeline.",
            query,
            Some(editor),
            colors,
        );
    }
    div()
        .flex()
        .flex_col()
        .gap_1()
        .p_2()
        .children(
            filtered
                .iter()
                .enumerate()
                .map(|(index, asset)| audio_row(*asset, index, colors, radii, editor)),
        )
        .into_any_element()
}

// -- text / transitions / effects / captions ----------------------------------

const TEXT_PRESETS: [(TextPresetKind, &str, &str); 3] = [
    (TextPresetKind::Title, "Title", "Bold statement text"),
    (
        TextPresetKind::LowerThird,
        "Lower Third",
        "Name and role strip",
    ),
    (TextPresetKind::Subtitle, "Subtitle", "Caption-style line"),
];

fn text_section(
    query: &str,
    colors: SemanticColors,
    radii: Radii,
    editor: &Entity<EditorState>,
) -> AnyElement {
    let filtered: Vec<(TextPresetKind, &'static str, &'static str)> = TEXT_PRESETS
        .iter()
        .filter(|entry| matches_query(entry.1, query) || matches_query(entry.2, query))
        .copied()
        .collect();
    if filtered.is_empty() {
        return no_matches(query, colors);
    }
    div()
        .flex()
        .flex_col()
        .gap_2()
        .p_2()
        .children(
            filtered
                .into_iter()
                .enumerate()
                .map(|(index, (kind, name, description))| {
                    let editor = editor.clone();
                    div()
                        .id(("browser-text-preset", index))
                        .flex()
                        .items_center()
                        .gap_2()
                        .p_2()
                        .rounded(radii.md)
                        .border_1()
                        .border_color(colors.border)
                        .bg(colors.panel_elevated)
                        .cursor_pointer()
                        .hover(move |style| {
                            style.bg(colors.accent_tint).border_color(colors.primary)
                        })
                        .on_click(move |_: &ClickEvent, _, cx| {
                            editor.update(cx, |editor, cx| {
                                if let Err(message) = editor.insert_text_preset(kind) {
                                    editor.status = message;
                                }
                                cx.notify();
                            });
                        })
                        .child(
                            div()
                                .flex_none()
                                .size(px(32.0))
                                .rounded(radii.sm)
                                .bg(colors.clip_text.opacity(0.16))
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(
                                    Icon::new(IconName::Text).size(16.0).color(colors.clip_text),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .min_w_0()
                                .child(Label::new(name))
                                .child(Label::new(description).muted()),
                        )
                }),
        )
        .into_any_element()
}

const TRANSITIONS: [(TransitionType, &str, &str); 4] = [
    (TransitionType::Fade, "Fade", "Blends opacity"),
    (
        TransitionType::CrossDissolve,
        "Dissolve",
        "Crossfades both sides",
    ),
    (TransitionType::Wipe, "Wipe", "Directional reveal"),
    (TransitionType::Slide, "Slide", "Pushes into frame"),
];

fn transitions_section(
    query: &str,
    colors: SemanticColors,
    radii: Radii,
    editor: &Entity<EditorState>,
) -> AnyElement {
    let filtered: Vec<(TransitionType, &'static str, &'static str)> = TRANSITIONS
        .iter()
        .filter(|entry| matches_query(entry.1, query) || matches_query(entry.2, query))
        .copied()
        .collect();
    if filtered.is_empty() {
        return no_matches(query, colors);
    }
    div()
        .flex()
        .flex_wrap()
        .gap_2()
        .p_2()
        .children(filtered.into_iter().enumerate().map(
            |(index, (transition, name, description))| {
                let editor = editor.clone();
                div()
                    .id(("browser-transition", index))
                    .flex()
                    .flex_col()
                    .flex_basis(px(88.0))
                    .flex_grow()
                    .gap_1()
                    .p_2()
                    .rounded(radii.md)
                    .border_1()
                    .border_color(colors.border)
                    .bg(colors.panel_elevated)
                    .cursor_pointer()
                    .hover(move |style| style.border_color(colors.clip_transition))
                    .on_click(move |_: &ClickEvent, _, cx| {
                        editor.update(cx, |editor, cx| {
                            if let Err(message) = editor.apply_transition_to_nearest_cut(transition)
                            {
                                editor.status = message;
                            }
                            cx.notify();
                        });
                    })
                    .child(
                        Icon::new(IconName::Transitions)
                            .size(18.0)
                            .color(colors.clip_transition),
                    )
                    .child(Label::new(name))
                    .child(Label::new(description).muted())
            },
        ))
        .into_any_element()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum GradePreset {
    Vivid,
    Warm,
    Cool,
    Reset,
}

impl GradePreset {
    const ALL: [Self; 4] = [Self::Vivid, Self::Warm, Self::Cool, Self::Reset];

    fn label(self) -> &'static str {
        match self {
            Self::Vivid => "Vivid",
            Self::Warm => "Warm",
            Self::Cool => "Cool",
            Self::Reset => "Reset grade",
        }
    }

    fn description(self) -> &'static str {
        match self {
            Self::Vivid => "Punchy saturation",
            Self::Warm => "Golden temperature",
            Self::Cool => "Blue temperature",
            Self::Reset => "Back to neutral",
        }
    }

    fn grade(self) -> ColorGrade {
        match self {
            Self::Vivid => ColorGrade {
                saturation: 1.4,
                contrast: 1.1,
                ..ColorGrade::default()
            },
            Self::Warm => ColorGrade {
                temperature: 0.5,
                saturation: 1.1,
                ..ColorGrade::default()
            },
            Self::Cool => ColorGrade {
                temperature: -0.5,
                ..ColorGrade::default()
            },
            Self::Reset => ColorGrade::default(),
        }
    }
}

fn effects_section(
    query: &str,
    colors: SemanticColors,
    radii: Radii,
    editor: &Entity<EditorState>,
) -> AnyElement {
    let filtered: Vec<GradePreset> = GradePreset::ALL
        .into_iter()
        .filter(|preset| {
            matches_query(preset.label(), query) || matches_query(preset.description(), query)
        })
        .collect();
    if filtered.is_empty() {
        return no_matches(query, colors);
    }
    div()
        .flex()
        .flex_wrap()
        .gap_2()
        .p_2()
        .children(filtered.into_iter().enumerate().map(|(index, preset)| {
            let editor = editor.clone();
            let accent = if preset == GradePreset::Reset {
                colors.muted_foreground
            } else {
                colors.clip_effect
            };
            div()
                .id(("browser-effect", index))
                .flex()
                .flex_col()
                .flex_basis(px(88.0))
                .flex_grow()
                .gap_1()
                .p_2()
                .rounded(radii.md)
                .border_1()
                .border_color(colors.border)
                .bg(colors.panel_elevated)
                .cursor_pointer()
                .hover(move |style| style.border_color(colors.clip_effect))
                .on_click(move |_: &ClickEvent, _, cx| {
                    editor.update(cx, |editor, cx| {
                        if let Err(message) = editor.set_selected_grade(preset.grade()) {
                            editor.status = message;
                        }
                        cx.notify();
                    });
                })
                .child(Icon::new(IconName::Effects).size(18.0).color(accent))
                .child(Label::new(preset.label()))
                .child(Label::new(preset.description()).muted())
        }))
        .into_any_element()
}

fn captions_section(
    captions: &[CaptionCue],
    query: &str,
    colors: SemanticColors,
    radii: Radii,
) -> AnyElement {
    if captions.is_empty() {
        return EmptyState::new("No captions yet")
            .icon(
                Icon::new(IconName::Captions)
                    .size(24.0)
                    .color(colors.muted_foreground),
            )
            .description("Captions added to the project appear here.")
            .into_any_element();
    }
    let filtered: Vec<&CaptionCue> = captions
        .iter()
        .filter(|cue| matches_query(&cue.text, query))
        .collect();
    if filtered.is_empty() {
        return no_matches(query, colors);
    }
    div()
        .flex()
        .flex_col()
        .gap_1()
        .p_2()
        .children(filtered.into_iter().map(|cue| {
            div()
                .flex()
                .items_start()
                .gap_2()
                .p_2()
                .rounded(radii.sm)
                .border_1()
                .border_color(colors.border)
                .bg(colors.card)
                .child(
                    Icon::new(IconName::Captions)
                        .size(14.0)
                        .color(colors.clip_caption),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_w_0()
                        .gap_1()
                        .child(
                            div()
                                .line_clamp(2)
                                .text_size(px(11.0))
                                .text_color(colors.foreground)
                                .child(cue.text.clone()),
                        )
                        .child(
                            div()
                                .text_size(px(9.0))
                                .text_color(colors.muted_foreground)
                                .child(format!(
                                    "{} – {}",
                                    format_duration(cue.start.as_ticks()),
                                    format_duration(cue.end.as_ticks())
                                )),
                        ),
                )
        }))
        .into_any_element()
}

// -- empty states -------------------------------------------------------------

fn no_matches(query: &str, colors: SemanticColors) -> AnyElement {
    EmptyState::new("No matches")
        .icon(
            Icon::new(IconName::Search)
                .size(24.0)
                .color(colors.muted_foreground),
        )
        .description(format!("Nothing matches \"{query}\"."))
        .into_any_element()
}

fn asset_empty(
    noun: &str,
    icon: IconName,
    description: &'static str,
    query: &str,
    import: Option<&Entity<EditorState>>,
    colors: SemanticColors,
) -> AnyElement {
    if !query.is_empty() {
        return no_matches(query, colors);
    }
    let mut empty = EmptyState::new(format!("No {noun} yet"))
        .icon(Icon::new(icon).size(24.0).color(colors.muted_foreground))
        .description(description);
    if let Some(editor) = import {
        let import_editor = editor.clone();
        empty = empty.action(
            Button::new("browser-empty-import", "Import media")
                .size(ButtonSize::Small)
                .on_click(move |_: &ClickEvent, _, cx| {
                    dialogs::import_media_dialog(import_editor.clone(), cx);
                }),
        );
    }
    empty.into_any_element()
}

// -- render -------------------------------------------------------------------

impl Render for Browser {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.ensure_focus_watch(window, cx);

        let colors = window.theme().colors;
        let radii = window.theme().radii;

        let (left_tab, assets, captions, grid, rail_open) = {
            let state = self.editor.read(cx);
            (
                state.left_tab,
                state.assets.clone(),
                state.project.captions.clone(),
                state.settings.browser_view != "list",
                state.settings.left_rail_open,
            )
        };
        if left_tab != self.last_left_tab {
            self.last_left_tab = left_tab;
            self.section = BrowserSection::from_left_tab(left_tab);
        }
        let section = self.section;
        let query = self
            .search_input
            .read(cx)
            .content_str()
            .trim()
            .to_lowercase();
        let editor = self.editor.clone();
        let section_count = match section {
            BrowserSection::Media => assets.len(),
            BrowserSection::Audio => assets
                .iter()
                .filter(|asset| asset.kind == MediaKind::Audio)
                .count(),
            _ => 0,
        };

        let rail = div()
            .flex()
            .flex_col()
            .flex_none()
            .items_center()
            .gap_1()
            .w(px(48.0))
            .h_full()
            .py_2()
            .border_r_1()
            .border_color(colors.border)
            .bg(colors.sidebar)
            .children(
                BrowserSection::ALL
                    .into_iter()
                    .enumerate()
                    .map(|(index, item)| {
                        icon_with_tooltip(
                            ("browser-rail-tip", index),
                            item.title(),
                            IconButton::new(("browser-rail", index), item.icon(), item.title())
                                .active(item == section)
                                .on_click(cx.listener(move |this, _: &ClickEvent, _window, cx| {
                                    this.select_section(item, cx);
                                })),
                        )
                    }),
            );

        let import_editor = editor.clone();
        let header = div()
            .flex()
            .flex_none()
            .items_center()
            .justify_between()
            .gap_2()
            .px_2()
            .pt_2()
            .pb_1()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .min_w_0()
                    .child(
                        div()
                            .truncate()
                            .text_size(px(12.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(colors.foreground)
                            .child(section.title()),
                    )
                    .when(
                        matches!(section, BrowserSection::Media | BrowserSection::Audio),
                        |this| {
                            this.child(
                                div()
                                    .text_size(px(10.0))
                                    .text_color(colors.muted_foreground)
                                    .child(section_count.to_string()),
                            )
                        },
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .child(icon_with_tooltip(
                        "browser-import-tip",
                        "Import media",
                        IconButton::new("browser-import", IconName::Import, "Import media")
                            .on_click(move |_: &ClickEvent, _, cx| {
                                dialogs::import_media_dialog(import_editor.clone(), cx);
                            }),
                    ))
                    .when(section == BrowserSection::Media, |this| {
                        let view = if grid { "list" } else { "grid" };
                        this.child(icon_with_tooltip(
                            "browser-view-tip",
                            if grid {
                                "Switch to list view"
                            } else {
                                "Switch to grid view"
                            },
                            IconButton::new(
                                "browser-view-toggle",
                                if grid { IconName::List } else { IconName::Grid },
                                "Toggle browser view",
                            )
                            .on_click(cx.listener(
                                move |this, _: &ClickEvent, _window, cx| {
                                    this.set_view(view, cx);
                                },
                            )),
                        ))
                    })
                    .child(icon_with_tooltip(
                        "browser-rail-toggle-tip",
                        if rail_open {
                            "Hide library rail"
                        } else {
                            "Show library rail"
                        },
                        IconButton::new(
                            "browser-rail-toggle",
                            if rail_open {
                                IconName::EyeOff
                            } else {
                                IconName::Eye
                            },
                            "Toggle library rail",
                        )
                        .on_click(cx.listener(
                            |this, _: &ClickEvent, _window, cx| {
                                this.toggle_rail(cx);
                            },
                        )),
                    )),
            );

        let focus_input = self.search_input.clone();
        let clear_input = self.search_input.clone();
        let search_row = div()
            .flex()
            .flex_none()
            .items_center()
            .gap_1()
            .px_2()
            .pb_2()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .on_mouse_down(
                        MouseButton::Left,
                        move |_: &gpui::MouseDownEvent, window, cx| {
                            let handle = focus_input.read(cx).focus_handle(cx);
                            window.focus(&handle);
                        },
                    )
                    .child(self.search_input.clone()),
            )
            .when(!query.is_empty(), |this| {
                this.child(icon_with_tooltip(
                    "browser-search-clear-tip",
                    "Clear search",
                    IconButton::new("browser-search-clear", IconName::Close, "Clear search")
                        .on_click(move |_: &ClickEvent, window, cx| {
                            clear_input.update(cx, |input, cx| input.set_content("", cx));
                            let handle = clear_input.read(cx).focus_handle(cx);
                            window.focus(&handle);
                        }),
                ))
            });

        let content = match section {
            BrowserSection::Media => media_section(&assets, &query, grid, colors, radii, &editor),
            BrowserSection::Audio => audio_section(&assets, &query, colors, radii, &editor),
            BrowserSection::Text => text_section(&query, colors, radii, &editor),
            BrowserSection::Transitions => transitions_section(&query, colors, radii, &editor),
            BrowserSection::Effects => effects_section(&query, colors, radii, &editor),
            BrowserSection::Captions => captions_section(&captions, &query, colors, radii),
        };

        let panel = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .h_full()
            .child(header)
            .child(search_row)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .id("browser-scroll")
                    .overflow_y_scroll()
                    .child(content),
            );

        let drop_editor = self.editor.clone();
        div()
            .flex()
            .flex_row()
            .w_full()
            .h_full()
            .min_w_0()
            .border_r_1()
            .border_color(colors.sidebar_border)
            .bg(colors.panel)
            .text_color(colors.foreground)
            .on_drop::<gpui::ExternalPaths>(move |paths, _window, cx| {
                dialogs::import_dropped_media(drop_editor.clone(), paths.paths().to_vec(), cx);
            })
            .when(rail_open, |this| this.child(rail))
            .child(panel)
    }
}

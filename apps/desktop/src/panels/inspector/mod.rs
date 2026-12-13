//! Inspector: document summary, lane flags, markers, and interactive
//! editing controls for the selected clip (split/delete/speed/volume/fades).

mod clip;
mod effects;
mod helpers;
mod overlays;
mod tracks;

use gpui::{Context, Entity, Subscription, Window, div, prelude::*};

use crate::components::{Button, ButtonSize, ButtonVariant, Label};
use crate::editor::EditorState;
use crate::theme::ActiveTheme;

pub(crate) struct Inspector {
    editor: Entity<EditorState>,
    _subscription: Subscription,
}

impl Inspector {
    pub(crate) fn new(editor: Entity<EditorState>, cx: &mut Context<Self>) -> Self {
        let subscription = cx.observe(&editor, |_, _, cx| cx.notify());
        Self {
            editor,
            _subscription: subscription,
        }
    }
}

impl Render for Inspector {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = window.theme().colors;
        let state = self.editor.read(cx);
        let project = &state.project;

        let selected = clip::snapshot(state);
        let lanes = tracks::lane_rows(self.editor.clone(), project);
        let selection_hint = match &selected {
            Some(sel) => format!("Selected: {}", sel.name),
            None => "Nothing selected — click a clip in the timeline.".to_string(),
        };
        let (clip_controls, audio_controls) =
            clip::controls(state, self.editor.clone(), selected.as_ref());

        div()
            .flex()
            .flex_col()
            .w_1_4()
            .h_full()
            .min_w_0()
            .border_l_1()
            .border_color(colors.border)
            .bg(colors.card)
            .text_color(colors.card_foreground)
            .child(
                div()
                    .flex_none()
                    .px_3()
                    .py_2()
                    .border_b_1()
                    .border_color(colors.border)
                    .child(Label::new("Inspector")),
            )
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap_1()
                    .px_3()
                    .py_2()
                    .border_b_1()
                    .border_color(colors.border)
                    .children(
                        ["Video", "Audio", "Effects", "Project"]
                            .into_iter()
                            .enumerate()
                            .map(|(tab, label)| {
                                let editor = self.editor.clone();
                                let active = state.inspector_tab == tab;
                                Button::new(("inspector-tab", tab), label)
                                    .size(ButtonSize::XSmall)
                                    .variant(if active {
                                        ButtonVariant::Default
                                    } else {
                                        ButtonVariant::Secondary
                                    })
                                    .on_click(move |_, _, cx| {
                                        editor.update(cx, |editor, cx| {
                                            editor.inspector_tab = tab;
                                            cx.notify();
                                        });
                                    })
                                    .into_any_element()
                            }),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .flex_1()
                    .min_h_0()
                    .p_3()
                    .id("inspector-scroll")
                    .overflow_y_scroll()
                    .when(state.inspector_tab == 3, |this| {
                        tracks::project_tab(this, project, self.editor.clone())
                    })
                    .when(state.inspector_tab == 0, |this| {
                        this.child(Label::new(selection_hint).muted())
                            .child(clip_controls)
                    })
                    .when(state.inspector_tab == 2, |this| {
                        this.child(effects::tab(
                            state,
                            project,
                            self.editor.clone(),
                            selected.as_ref(),
                        ))
                    })
                    .when(state.inspector_tab == 1, |this| {
                        this.child(Label::new("Lanes").muted())
                            .child(lanes)
                            .child(audio_controls)
                    }),
            )
    }
}

//! App shell: owns the editor entity, hosts panels, and runs the transport
//! ticker. Panels observe the editor and re-render on change; actions
//! (menus/buttons/keys) update the same entity, so every surface edits one
//! shared document.

use gpui::{Entity, Subscription, Window, div, prelude::*};

use crate::editor::EditorState;
use crate::panels::{Browser, Inspector, Preview, TimelinePanel};
use crate::theme::ActiveTheme;

/// Ticks advanced per 30fps transport pulse (120_000 / 30 = 4000).
const TRANSPORT_PULSE_TICKS: i64 = 4_000;

pub(crate) struct Shell {
    browser: Entity<Browser>,
    preview: Entity<Preview>,
    inspector: Entity<Inspector>,
    timeline: Entity<TimelinePanel>,
    editor: Entity<EditorState>,
    _editor_observer: Subscription,
}

impl Shell {
    pub(crate) fn new(editor: Entity<EditorState>, cx: &mut gpui::Context<Self>) -> Self {
        let editor_observer = cx.observe(&editor, |this, _, cx| {
            this.editor_status_changed(cx);
        });
        Self {
            browser: cx.new(|cx| Browser::new(editor.clone(), cx)),
            preview: cx.new(|cx| Preview::new(editor.clone(), cx)),
            inspector: cx.new(|cx| Inspector::new(editor.clone(), cx)),
            timeline: cx.new(|cx| TimelinePanel::new(editor.clone(), cx)),
            editor,
            _editor_observer: editor_observer,
        }
    }

    fn editor_status_changed(&mut self, cx: &mut gpui::Context<Self>) {
        cx.notify();
    }
}

impl Render for Shell {
    fn render(&mut self, window: &mut Window, _cx: &mut gpui::Context<Self>) -> impl IntoElement {
        let colors = window.theme().colors;
        let editor = self.editor.read(_cx);
        let status = editor.status_line();

        div()
            .flex()
            .flex_col()
            .size_full()
            .bg(colors.background)
            .text_color(colors.foreground)
            .child(
                div()
                    .flex()
                    .h_2_3()
                    .border_b_1()
                    .border_color(colors.border)
                    .child(self.browser.clone())
                    .child(self.preview.clone())
                    .child(self.inspector.clone()),
            )
            .child(self.timeline.clone())
            .child(
                div()
                    .flex_none()
                    .px_3()
                    .py_1()
                    .border_t_1()
                    .border_color(colors.border)
                    .bg(colors.muted)
                    .text_color(colors.muted_foreground)
                    .text_xs()
                    .child(status),
            )
    }
}

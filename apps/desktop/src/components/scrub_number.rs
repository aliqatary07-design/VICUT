//! ScrubNumberInput (Phase 3): a numeric label with three gestures —
//! horizontal drag scrubs with live preview and commits ONE undo
//! checkpoint on mouse-up (driven by the editor transaction/drag
//! machinery), right-click resets to the field default (journaled),
//! double-click opens the exact-typing TextInput. Mouse move/up are
//! forwarded globally by the shell while the drag is active.

use gpui::{CursorStyle, Entity, MouseButton, MouseDownEvent, div, prelude::*};

use crate::components::Label;
use crate::editor::{EditorState, ScrubTarget};

pub(crate) fn scrub_number(
    id: (&'static str, usize),
    editor: Entity<EditorState>,
    target: ScrubTarget,
    value_text: String,
) -> impl IntoElement {
    let drag_editor = editor.clone();
    let drag_target = target.clone();
    let wheel_editor = editor.clone();
    let wheel_target = target.clone();
    let reset_editor = editor.clone();
    let reset_target = target.clone();
    div()
        .id(id)
        .flex_none()
        .cursor(CursorStyle::ResizeLeftRight)
        .px_1()
        .child(Label::new(value_text).muted())
        .on_scroll_wheel(move |event: &gpui::ScrollWheelEvent, _window, cx| {
            let dy: f32 = match event.delta {
                gpui::ScrollDelta::Pixels(p) => p.y.into(),
                gpui::ScrollDelta::Lines(p) => p.y * 24.0,
            };
            if dy.abs() < 0.01 {
                return;
            }
            cx.stop_propagation();
            let dir = if dy > 0.0 { 1.0 } else { -1.0 };
            let step = if event.modifiers.shift { 0.2 } else { 1.0 };
            let target = wheel_target.clone();
            wheel_editor.update(cx, |e, cx| {
                e.nudge_scrub(&target, dir * step);
                cx.notify();
            });
        })
        .on_mouse_down(
            MouseButton::Left,
            move |event: &MouseDownEvent, window, cx| {
                let x: f32 = event.position.x.into();
                if event.click_count >= 2 {
                    let target = drag_target.clone();
                    drag_editor.update(cx, |e, cx| {
                        e.open_scrub_typing(target, window, cx);
                        cx.notify();
                    });
                } else {
                    let target = drag_target.clone();
                    drag_editor.update(cx, |e, cx| {
                        e.begin_scrub(target, x);
                        cx.notify();
                    });
                }
            },
        )
        .on_mouse_down(
            MouseButton::Right,
            move |_event: &MouseDownEvent, _window, cx| {
                let target = reset_target.clone();
                reset_editor.update(cx, |e, cx| {
                    e.scrub_reset_default(&target);
                    cx.notify();
                });
            },
        )
}

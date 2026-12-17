//! Horizontal value slider for zoom, volume, opacity and similar numeric
//! controls.
//!
//! Drag tracking uses GPUI's drag system (`on_drag` + `on_drag_move`)
//! because `window.on_mouse_event` listeners can only be registered during
//! the paint phase (`window.rs:3416-3423`), while an element's mouse-down
//! callback is dispatched outside of it. GPUI documents drag events for
//! exactly this case: "draggable UIs that don't conform to a drag and drop
//! style interaction, like resizing" (`elements/div.rs:275-306`), and
//! `DragMoveEvent` carries the element bounds, so pointer moves keep
//! arriving even outside the slider. The initial click maps through the
//! track bounds captured during prepaint via `on_children_prepainted`.

use std::cell::RefCell;
use std::rc::Rc;

use gpui::{
    App, Bounds, ElementId, Empty, IntoElement, MouseButton, MouseDownEvent, Pixels, RenderOnce,
    SharedString, Window, div, prelude::*, px, relative, transparent_black,
};

use crate::theme::ActiveTheme;

type ChangeHandler = Rc<dyn Fn(f64, &mut Window, &mut App) + 'static>;
type FormatHandler = Box<dyn Fn(f64) -> SharedString + 'static>;

/// Drag payload: carries the source slider id so several sliders sharing
/// this payload type only react to the drag that started on themselves.
struct SliderDrag {
    id: ElementId,
}

/// Map a pointer x coordinate onto a value inside `[min, max]`, optionally
/// snapped to `step`.
fn value_at_x(x: Pixels, bounds: &Bounds<Pixels>, min: f64, max: f64, step: Option<f64>) -> f64 {
    let width: f32 = bounds.size.width.into();
    if width <= f32::EPSILON || max <= min {
        return min;
    }

    let left: f32 = bounds.origin.x.into();
    let x: f32 = x.into();
    let fraction = ((x - left) / width).clamp(0.0, 1.0) as f64;
    let raw = min + fraction * (max - min);

    match step {
        Some(step) if step > 0.0 => (min + ((raw - min) / step).round() * step).clamp(min, max),
        _ => raw.clamp(min, max),
    }
}

#[derive(IntoElement)]
pub(crate) struct Slider {
    id: ElementId,
    min: f64,
    max: f64,
    value: f64,
    step: Option<f64>,
    on_change: Option<ChangeHandler>,
    format_value: Option<FormatHandler>,
}

impl Slider {
    pub(crate) fn new(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            min: 0.0,
            max: 1.0,
            value: 0.0,
            step: None,
            on_change: None,
            format_value: None,
        }
    }

    pub(crate) fn min(mut self, min: f64) -> Self {
        self.min = min;
        self
    }

    pub(crate) fn max(mut self, max: f64) -> Self {
        self.max = max;
        self
    }

    pub(crate) fn value(mut self, value: f64) -> Self {
        self.value = value;
        self
    }

    pub(crate) fn step(mut self, step: f64) -> Self {
        self.step = Some(step);
        self
    }

    pub(crate) fn on_change(
        mut self,
        handler: impl Fn(f64, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_change = Some(Rc::new(handler));
        self
    }

    /// Optional value readout rendered to the right of the track.
    pub(crate) fn format_value(mut self, format: impl Fn(f64) -> SharedString + 'static) -> Self {
        self.format_value = Some(Box::new(format));
        self
    }
}

impl RenderOnce for Slider {
    fn render(self, window: &mut Window, _cx: &mut App) -> impl IntoElement {
        let theme = window.theme();
        let colors = theme.colors;

        let min = self.min;
        let max = self.max;
        let value = self.value;
        let step = self.step;
        let span = max - min;
        let fraction = if span > 0.0 {
            ((value - min) / span).clamp(0.0, 1.0) as f32
        } else {
            0.0
        };

        // Track bounds for the initial click; refreshed every prepaint.
        let track_bounds: Rc<RefCell<Option<Bounds<Pixels>>>> = Rc::new(RefCell::new(None));
        let click_bounds = track_bounds.clone();
        let click_change = self.on_change.clone();
        let drag_change = self.on_change.clone();
        let wheel_change = self.on_change.clone();
        let drag_id = self.id.clone();

        let mut root = div()
            .on_children_prepainted(move |bounds, _, _| {
                if let Some(track) = bounds.first() {
                    *track_bounds.borrow_mut() = Some(track.clone());
                }
            })
            .id(self.id)
            .relative()
            .flex()
            .items_center()
            .w_full()
            .h(px(20.0))
            .px(px(6.0))
            .rounded_full()
            .border_1()
            .border_color(transparent_black());

        root = root
            .tab_index(0)
            .focus(|style| style.border_color(colors.focus_ring))
            .hover(move |style| style.border_color(colors.border))
            .cursor_pointer()
            .on_scroll_wheel(move |event: &gpui::ScrollWheelEvent, window, cx| {
                let dy: f32 = match event.delta {
                    gpui::ScrollDelta::Pixels(p) => p.y.into(),
                    gpui::ScrollDelta::Lines(p) => p.y * 24.0,
                };
                if dy.abs() < 0.01 {
                    return;
                }
                cx.stop_propagation();
                let delta = step.unwrap_or((span / 40.0).max(0.001));
                let dir = if dy > 0.0 { 1.0 } else { -1.0 };
                let next = (value + dir * delta).clamp(min, max);
                if let Some(handler) = wheel_change.as_ref() {
                    handler(next, window, cx);
                }
            })
            .on_mouse_down(
                MouseButton::Left,
                move |event: &MouseDownEvent, window, cx| {
                    let bounds = click_bounds.borrow().as_ref().cloned();
                    if let Some(bounds) = bounds {
                        let value = value_at_x(event.position.x, &bounds, min, max, step);
                        if let Some(handler) = click_change.as_ref() {
                            handler(value, window, cx);
                        }
                    }
                },
            )
            .on_drag(
                SliderDrag {
                    id: drag_id.clone(),
                },
                |_, _, _, cx: &mut App| cx.new(|_| Empty),
            )
            .on_drag_move::<SliderDrag>(move |event, window, cx| {
                if event.drag(cx).id != drag_id {
                    return;
                }
                let value = value_at_x(event.event.position.x, &event.bounds, min, max, step);
                if let Some(handler) = drag_change.as_ref() {
                    handler(value, window, cx);
                }
            });

        let track = div()
            .relative()
            .flex()
            .items_center()
            .flex_1()
            .h(px(4.0))
            .rounded_full()
            .bg(colors.secondary)
            .child(
                div()
                    .h_full()
                    .rounded_full()
                    .bg(colors.primary)
                    .w(relative(fraction)),
            )
            .child(
                div()
                    .absolute()
                    .top(px(-4.0))
                    .left(relative(fraction))
                    .ml(px(-6.0))
                    .w(px(12.0))
                    .h(px(12.0))
                    .rounded_full()
                    .bg(colors.primary_foreground)
                    .border_2()
                    .border_color(colors.primary)
                    .shadow_sm(),
            );

        match self.format_value {
            Some(format) => root.child(track).child(
                div()
                    .flex_none()
                    .ml(px(8.0))
                    .text_size(px(11.0))
                    .text_color(colors.muted_foreground)
                    .child(format(value)),
            ),
            None => root.child(track),
        }
    }
}

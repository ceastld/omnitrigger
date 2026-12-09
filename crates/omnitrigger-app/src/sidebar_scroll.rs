//! 侧栏导航独立滚动，滚动条与滚轮共用同一个 GPUI 偏移量。

use std::{cell::Cell, rc::Rc};

use gpui::{
    canvas, div, fill, point, prelude::*, px, size, Bounds, DispatchPhase, Div, HitboxBehavior,
    MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, ScrollHandle,
};

use crate::theme;

#[derive(Default)]
pub(super) struct SidebarScroll {
    handle: ScrollHandle,
    grab: Rc<Cell<Option<Pixels>>>,
}

impl SidebarScroll {
    pub(super) fn render(&self, content: Div) -> Div {
        div()
            .relative()
            .flex_1()
            .min_h_0()
            .child(
                div()
                    .id("sidebar-scroll")
                    .size_full()
                    .overflow_y_scroll()
                    .track_scroll(&self.handle)
                    .child(content),
            )
            .child(self.scrollbar())
    }

    fn scrollbar(&self) -> impl IntoElement {
        let handle = self.handle.clone();
        let measure = handle.clone();
        let grab = self.grab.clone();
        canvas(
            move |bounds, window, _| {
                // 滚动元素先完成预绘制，此处读到的是本帧的视口和内容高度。
                let geometry = ScrollbarGeometry::measure(bounds, &measure)?;
                Some((
                    window.insert_hitbox(bounds, HitboxBehavior::Normal),
                    geometry,
                ))
            },
            move |_, state, window, _| {
                let Some((hitbox, geometry)) = state else {
                    grab.set(None);
                    return;
                };
                let owner = window.current_view();
                window.paint_quad(
                    fill(geometry.thumb, theme::hsla(theme::TEXT_DIM, 0.45)).corner_radii(px(1.5)),
                );

                let press_handle = handle.clone();
                let press_grab = grab.clone();
                window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| {
                    if phase != DispatchPhase::Bubble
                        || event.button != MouseButton::Left
                        || !hitbox.is_hovered(window)
                    {
                        return;
                    }
                    let offset = if (geometry.thumb.top()..=geometry.thumb.bottom())
                        .contains(&event.position.y)
                    {
                        event.position.y - geometry.thumb.top()
                    } else {
                        geometry.thumb.size.height / 2.
                    };
                    press_grab.set(Some(offset));
                    geometry.scroll_to(&press_handle, event.position.y - offset);
                    cx.notify(owner);
                    cx.stop_propagation();
                });

                let move_grab = grab.clone();
                window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
                    if phase != DispatchPhase::Capture {
                        return;
                    }
                    if event.pressed_button != Some(MouseButton::Left) {
                        move_grab.set(None);
                    } else if let Some(offset) = move_grab.get() {
                        geometry.scroll_to(&handle, event.position.y - offset);
                        cx.notify(owner);
                        cx.stop_propagation();
                    }
                });
                window.on_mouse_event(move |event: &MouseUpEvent, phase, _, _| {
                    if phase == DispatchPhase::Capture && event.button == MouseButton::Left {
                        grab.set(None);
                    }
                });
            },
        )
        .absolute()
        .top(px(4.))
        .right(px(2.))
        .bottom(px(4.))
        .w(px(10.))
    }
}

#[derive(Clone, Copy)]
struct ScrollbarGeometry {
    track: Bounds<Pixels>,
    thumb: Bounds<Pixels>,
    limit: Pixels,
}

impl ScrollbarGeometry {
    fn measure(bounds: Bounds<Pixels>, handle: &ScrollHandle) -> Option<Self> {
        let limit = handle.max_offset().height;
        let viewport = handle.bounds().size.height;
        if limit <= px(0.) || bounds.size.height <= px(0.) || viewport <= px(0.) {
            return None;
        }

        let ratio = f32::from(viewport) / f32::from(viewport + limit);
        let thumb_height = (bounds.size.height * ratio)
            .max(px(28.))
            .min(bounds.size.height);
        let thumb_width = px(3.);
        let track = Bounds::new(
            point(
                bounds.left() + (bounds.size.width - thumb_width) / 2.,
                bounds.top(),
            ),
            size(thumb_width, bounds.size.height),
        );
        let progress = (f32::from(-handle.offset().y) / f32::from(limit)).clamp(0., 1.);
        let thumb = Bounds::new(
            point(
                track.left(),
                track.top() + (track.size.height - thumb_height) * progress,
            ),
            size(track.size.width, thumb_height),
        );

        Some(Self {
            track,
            thumb,
            limit,
        })
    }

    fn scroll_to(self, handle: &ScrollHandle, thumb_top: Pixels) {
        let travel = self.track.size.height - self.thumb.size.height;
        if travel > px(0.) {
            let progress =
                (f32::from(thumb_top - self.track.top()) / f32::from(travel)).clamp(0., 1.);
            handle.set_offset(point(handle.offset().x, -self.limit * progress));
        }
    }
}

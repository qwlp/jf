use super::*;

pub(super) fn bindings(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("ctrl-=", ZoomIn, None),
        KeyBinding::new("ctrl-+", ZoomIn, None),
        KeyBinding::new("ctrl-shift-+", ZoomIn, None),
        KeyBinding::new("ctrl-shift-=", ZoomIn, None),
        KeyBinding::new("ctrl--", ZoomOut, None),
        KeyBinding::new("ctrl-0", ResetZoom, None),
    ]);
}

impl Debugger {
    pub(super) fn code_row_height(&self) -> f32 {
        25. * self.text_zoom
    }

    pub(super) fn set_text_zoom(&mut self, zoom: f32, cx: &mut Context<Self>) {
        let zoom = zoom.clamp(0.6, 2.4);
        let ratio = zoom / self.text_zoom;
        if (ratio - 1.).abs() < f32::EPSILON {
            return;
        }
        self.scroll_motion = None;
        self.bytecode_scroll_motion = None;
        self.native_scroll_motion = None;
        // Keep the same topmost line visible in both independently scrolled panes.
        for scroll in [
            &self.editor_scroll,
            &self.bytecode_scroll,
            &self.native.scroll,
        ] {
            let handle = scroll.0.borrow().base_handle.clone();
            let mut offset = handle.offset();
            if f32::from(offset.y) != 0. {
                offset.y *= ratio;
                handle.set_offset(offset);
            }
        }
        self.text_zoom = zoom;
        cx.notify();
    }

    pub(super) fn zoom_wheel_listener(&self, cx: &Context<Self>) -> impl IntoElement {
        let view = cx.entity().downgrade();
        // Capture before lists consume the wheel so Ctrl+wheel never scrolls them.
        canvas(
            |_, _, _| (),
            move |_, _, window, _| {
                let view = view.clone();
                window.on_mouse_event(move |event: &ScrollWheelEvent, phase, _, cx| {
                    if phase == DispatchPhase::Capture && event.modifiers.control {
                        let delta = f32::from(event.delta.pixel_delta(px(25.)).y);
                        if delta != 0. {
                            let _ = view.update(cx, |s, cx| {
                                let steps = (delta / 25.).clamp(-3., 3.);
                                s.set_text_zoom(s.text_zoom + steps * 0.1, cx);
                            });
                            cx.stop_propagation();
                        }
                    }
                });
            },
        )
        .absolute()
        .size_full()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ::core::prelude::v1::test;

    #[gpui::test]
    fn keyboard_and_wheel_zoom(cx: &mut TestAppContext) {
        cx.update(|cx| {
            cx.set_global(Theme::load(None));
            bindings(cx);
            input::bindings(cx);
        });
        let (view, cx) = cx.add_window_view(|window, cx| {
            let mut view = Debugger::new(cx);
            view.layout_path = None;
            window.focus(&view.focus);
            view
        });
        cx.run_until_parked();
        for key in ["ctrl-=", "ctrl-+", "ctrl-shift-+", "ctrl-shift-="] {
            cx.simulate_keystrokes(key);
        }
        view.update(cx, |s, _| assert!((s.text_zoom - 1.4).abs() < 0.001));
        cx.simulate_keystrokes("ctrl--");
        view.update(cx, |s, _| assert!((s.text_zoom - 1.3).abs() < 0.001));
        cx.simulate_keystrokes("ctrl-0");
        view.update(cx, |s, cx| {
            s.setup = true;
            cx.notify();
        });
        cx.run_until_parked();
        // The bindings must also work while a target configuration field has focus.
        cx.update(|window, cx| window.focus(&view.read(cx).fields[0].focus_handle(cx)));
        cx.simulate_keystrokes("ctrl-=");
        view.update(cx, |s, _| assert!((s.text_zoom - 1.1).abs() < 0.001));
        cx.simulate_keystrokes("ctrl-0");
        let position = cx
            .debug_bounds("line")
            .map(|b| b.center())
            .unwrap_or(point(px(120.), px(140.)));
        for (control, delta, expected) in [(true, 1., 1.1), (true, -1., 1.), (false, 1., 1.)] {
            cx.simulate_event(ScrollWheelEvent {
                position,
                delta: ScrollDelta::Lines(point(0., delta)),
                modifiers: Modifiers {
                    control,
                    ..Default::default()
                },
                ..Default::default()
            });
            cx.run_until_parked();
            view.update(cx, |s, _| assert!((s.text_zoom - expected).abs() < 0.001));
        }
    }
}

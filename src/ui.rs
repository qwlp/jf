use super::*;

impl Debugger {
    pub(super) fn column_header(&self, left: &str, right: &str) -> impl IntoElement {
        let first_width = match left {
            "Frame" => 64.,
            "Thread ID" => 80.,
            _ => 135.,
        };
        div()
            .h(px(25.))
            .min_w_0()
            .whitespace_nowrap()
            .flex_shrink_0()
            .flex()
            .items_center()
            .border_b_1()
            .border_color(self.theme.color("lighter_background"))
            .text_color(self.theme.color("muted"))
            .text_xs()
            .child(
                div()
                    .w(px(first_width))
                    .flex_shrink_0()
                    .px_3()
                    .h_full()
                    .flex()
                    .items_center()
                    .child(left.to_owned()),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .flex()
                    .items_center()
                    .px_3()
                    .border_l_1()
                    .border_color(self.theme.color("lighter_background"))
                    .child(right.to_owned()),
            )
    }
    pub(super) fn value_table(&self, cx: &mut Context<Self>) -> impl IntoElement {
        self.inspection_table(cx)
    }
    pub(super) fn breakpoint_table(&self, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .child(self.column_header("Location", "State"))
            .child(
                div()
                    .id("breakpoint-list")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .when(self.breakpoints.is_empty(), |s| {
                        s.child(
                            div()
                                .p_6()
                                .flex()
                                .flex_col()
                                .items_center()
                                .gap_2()
                                .text_color(self.theme.color("muted"))
                                .child(
                                    self.icon("breakpoint")
                                        .size(px(22.))
                                        .text_color(self.theme.color("muted")),
                                )
                                .child(div().text_xs().child("No breakpoints set"))
                                .child(
                                    div()
                                        .text_xs()
                                        .opacity(0.75)
                                        .child("Click a line gutter in Source to add one."),
                                ),
                        )
                    })
                    .children(self.breakpoints.iter().enumerate().map(|(i, bp)| {
                        let remove = bp.clone();
                        let jump = bp.clone();
                        div()
                            .id(("breakpoint-entry", i))
                            .h(px(27.))
                            .flex()
                            .items_center()
                            .px_3()
                            .gap_2()
                            .cursor_pointer()
                            .hover(|s| s.bg(self.theme.color("lighter_background")))
                            .on_click(cx.listener(move |s, _, _, cx| {
                                if let Some((class, line_str)) = jump.rsplit_once(':') {
                                    if let Ok(line) = line_str.parse::<usize>() {
                                        let outer = class.split('$').next().unwrap_or(class);
                                        if outer != s.source_class {
                                            let path = std::path::Path::new(&s.source_root)
                                                .join(format!("{}.java", outer.replace('.', "/")));
                                            if let Ok(source) = std::fs::read_to_string(&path) {
                                                s.open_or_activate_buffer(
                                                    path.to_string_lossy().into_owned(),
                                                    outer.into(),
                                                    source,
                                                    true,
                                                );
                                                s.sync_target_for_active_source(false, false, cx);
                                            }
                                        }
                                        s.layout.activate(dock::Tab::Source);
                                        s.jump_to_source_line(line);
                                        cx.notify();
                                    }
                                }
                            }))
                            .child({
                                let (status_label, status_color) = self.source_breakpoint_status(bp);
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .child(
                                        div()
                                            .size(px(7.))
                                            .rounded_full()
                                            .bg(self.theme.color(status_color)),
                                    )
                                    .child(div().flex_1().min_w_0().truncate().child(bp.clone()))
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(self.theme.color("muted"))
                                            .child(status_label),
                                    )
                            })
                            .child(
                                div()
                                    .id(("delete-breakpoint", i))
                                    .p_1()
                                    .cursor_pointer()
                                    .child(self.icon("close").size(px(12.)))
                                    .on_click(cx.listener(move |s, _, _, cx| {
                                        s.breakpoints.remove(&remove);
                                        s.confirmed.remove(&remove);
                                        if s.session.is_some() {
                                            s.send(&format!("clear {remove}"));
                                        }
                                        if let Some(session) = &s.native.session {
                                            session.send(crate::native::Action::SourceBreakpoints(
                                                s.breakpoints.iter().cloned().collect(),
                                            ));
                                        }
                                        cx.stop_propagation();
                                        cx.notify();
                                    })),
                            )
                    })),
            )
    }
    pub(super) fn select_frame(&mut self, index: usize) {
        if self.session.is_none() || self.step_started.is_some() {
            return;
        }
        if index > self.selected_frame {
            self.send(&format!("up {}", index - self.selected_frame));
        } else if index < self.selected_frame {
            self.send(&format!("down {}", self.selected_frame - index));
        }
        self.selected_frame = index;
    }
}

impl Debugger {
    pub(super) fn source_editor(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let source_mode = self.tab == "Source";
        uniform_list(
            "source-scroll",
            if source_mode {
                self.source_lines.len()
            } else {
                self.bytecode_lines.len()
            },
            cx.processor(|this, range: std::ops::Range<usize>, _, cx| {
                let source_mode = this.tab == "Source";
                let marker_available = this.current_location.as_ref().is_none_or(|loc| {
                    loc.class.split('$').next() == Some(this.source_class.as_str())
                });
                let has_breakpoints = source_mode && !this.breakpoints.is_empty();
                let active_search_line = this
                    .search_open
                    .then(|| this.search_matches.get(this.search_cursor).copied())
                    .flatten();
                range
                    .map(|i| {
                        let line = if source_mode {
                            this.source_lines[i].clone()
                        } else {
                            this.bytecode_lines[i].clone()
                        };
                        let n = i + 1;
                        let bp_key = has_breakpoints.then(|| format!("{}:{n}", this.source_class));
                        let enabled = bp_key
                            .as_ref()
                            .is_some_and(|bp| this.breakpoints.contains(bp));
                        let bp_color = if enabled {
                            this.source_breakpoint_status(bp_key.as_ref().unwrap()).1
                        } else {
                            "lighter_background"
                        };
                        let current =
                            source_mode && marker_available && this.current_line == Some(n);
                        let is_search_hit = this.search_open
                            && source_mode
                            && this.search_matches.binary_search(&n).is_ok();
                        let is_active_search = active_search_line == Some(n);
                        let marker_offset = this
                            .execution_motion
                            .as_ref()
                            .map(|m| (m.value - n as f32) * this.code_row_height())
                            .unwrap_or(0.);
                        let trail = this
                            .line_trail
                            .filter(|(line, _)| source_mode && *line == n)
                            .map(|(_, start)| (1. - start.elapsed().as_secs_f32() / 0.18).max(0.))
                            .unwrap_or(0.);
                        let animated_here = source_mode
                            && marker_available
                            && this.current_line.is_some()
                            && marker_offset > -this.code_row_height()
                            && marker_offset < this.code_row_height();
                        let row_bg = if is_active_search {
                            blend(
                                this.theme.color("background"),
                                this.theme.color("accent"),
                                0.18,
                            )
                        } else if is_search_hit {
                            blend(
                                this.theme.color("background"),
                                this.theme.color("accent"),
                                0.08,
                            )
                        } else {
                            blend(
                                this.theme.color("background"),
                                this.theme.color("accent"),
                                trail * 0.09,
                            )
                        };
                        let spans = if source_mode {
                            this.source_highlights
                                .get(i)
                                .map(Vec::as_slice)
                                .unwrap_or(&[])
                        } else {
                            &[]
                        };
                        let row = div()
                            .id(("line", n))
                            .relative()
                            .overflow_hidden()
                            .flex()
                            .items_center()
                            .h(px(this.code_row_height()))
                            .min_w(px(this.editor_width))
                            .bg(row_bg)
                            .when(animated_here, |s| {
                                s.child(
                                    div()
                                        .absolute()
                                        .top(px(marker_offset))
                                        .left_0()
                                        .w_full()
                                        .h(px(this.code_row_height()))
                                        .bg(this.theme.color("accent"))
                                        .opacity(0.10),
                                )
                            })
                            .hover(|s| s.bg(this.theme.color("lighter_background")))
                            .child(
                                div()
                                    .id(("gutter", n))
                                    .w(px(30.))
                                    .h(px(this.code_row_height()))
                                    .flex_shrink_0()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .cursor_pointer()
                                    .hover(|s| s.bg(this.theme.color("selection")))
                                    .child(
                                        div()
                                            .size(px(if enabled { 9. } else { 7. }))
                                            .rounded_full()
                                            .opacity(if enabled { 1.0 } else { 0.35 })
                                            .bg(this.theme.color(bp_color)),
                                    )
                                    .on_click(cx.listener(move |s, event: &ClickEvent, window, cx| {
                                        window.focus(&s.focus);
                                        if source_mode && !event.modifiers().alt {
                                            s.sync_target_for_active_source(false, false, cx);
                                            s.toggle_breakpoint(n);
                                            cx.notify();
                                        }
                                    })),
                            )
                            .child(
                                div()
                                    .w(px(44. * this.text_zoom))
                                    .flex_shrink_0()
                                    .text_color(this.theme.color(if current {
                                        "accent"
                                    } else {
                                        "muted"
                                    }))
                                    .child(format!("{n:>3}")),
                            )
                            .child(
                                div()
                                    .w(px(20.))
                                    .h(px(this.code_row_height()))
                                    .relative()
                                    .flex_shrink_0()
                                    .text_color(this.theme.color("accent"))
                                    .when(animated_here, |s| {
                                        s.child(
                                            div()
                                                .absolute()
                                                .top(px(marker_offset + 4. * this.text_zoom))
                                                .left_0()
                                                .child(
                                                    this.icon("play")
                                                        .size(px(16. * this.text_zoom))
                                                        .text_color(this.theme.color("accent")),
                                                ),
                                        )
                                    }),
                            )
                            .child(
                                div()
                                    .pr_6()
                                    .text_color(this.theme.color("foreground"))
                                    .child(styled_source_line(line, spans, &this.theme)),
                            )
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |s, event: &MouseDownEvent, window, cx| {
                                    if source_mode && event.modifiers.alt {
                                        window.focus(&s.focus);
                                        s.run_to_line(n, cx);
                                        cx.notify();
                                        cx.stop_propagation();
                                    }
                                }),
                            );
                        row.into_any_element()
                    })
                    .collect()
            }),
        )
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|s, _, _, cx| {
                s.focused_pane = "editor";
                cx.notify();
            }),
        )
        .bg(self.theme.color("background"))
        .with_horizontal_sizing_behavior(ListHorizontalSizingBehavior::Unconstrained)
        .track_scroll(self.editor_scroll.clone())
        .flex_1()
        .min_h_0()
        .font_family(self.theme.font.clone())
        .text_size(px(14. * self.text_zoom))
    }
}

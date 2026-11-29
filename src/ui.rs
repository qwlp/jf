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
                                .p_4()
                                .text_color(self.theme.color("muted"))
                                .child("Click beside a source line to add a breakpoint."),
                        )
                    })
                    .children(self.breakpoints.iter().enumerate().map(|(i, bp)| {
                        let remove = bp.clone();
                        div()
                            .id(("breakpoint-entry", i))
                            .h(px(27.))
                            .flex()
                            .items_center()
                            .px_3()
                            .gap_2()
                            .hover(|s| s.bg(self.theme.color("lighter_background")))
                            .child(
                                div()
                                    .size(px(7.))
                                    .rounded_full()
                                    .bg(self.theme.color(self.source_breakpoint_status(bp).1)),
                            )
                            .child(div().flex_1().child(bp.clone()))
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(self.theme.color("muted"))
                                    .child(self.source_breakpoint_status(bp).0),
                            )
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
        self.refresh_stop();
    }
}

pub(super) fn parse_locals(text: &str) -> Vec<(String, String)> {
    text.lines()
        .filter_map(|line| {
            let (k, v) = line.split_once(" = ")?;
            Some((k.trim().to_owned(), v.trim().to_owned()))
        })
        .collect()
}
pub(super) fn parse_stack(text: &str) -> Vec<(usize, String)> {
    text.lines()
        .filter_map(|line| {
            let rest = line.trim().strip_prefix('[')?;
            let (index, description) = rest.split_once(']')?;
            Some((index.parse().ok()?, description.trim().to_owned()))
        })
        .collect()
}
pub(super) fn parse_threads(text: &str) -> Vec<(String, String)> {
    text.lines()
        .filter_map(|line| {
            let rest = line.trim().split_once(')')?.1.trim();
            let end = rest.find(char::is_whitespace)?;
            let id = &rest[..end];
            id.parse::<u64>().ok()?;
            Some((id.to_owned(), rest[end..].trim().to_owned()))
        })
        .collect()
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
                range
                    .map(|i| {
                        let line = if source_mode {
                            this.source_lines[i].clone()
                        } else {
                            this.bytecode_lines[i].clone()
                        };
                        let n = i + 1;
                        let bp = format!("{}:{n}", this.source_class);
                        let enabled = source_mode && this.breakpoints.contains(&bp);
                        let current =
                            source_mode && marker_available && this.current_line == Some(n);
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
                        let row = div()
                            .id(("line", n))
                            .relative()
                            .overflow_hidden()
                            .flex()
                            .items_center()
                            .h(px(this.code_row_height()))
                            .min_w(px(this.editor_width))
                            .bg(blend(
                                this.theme.color("background"),
                                this.theme.color("accent"),
                                trail * 0.09,
                            ))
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
                                    .child(div().size(px(9.)).rounded_full().bg(this.theme.color(
                                        if enabled {
                                            this.source_breakpoint_status(&bp).1
                                        } else {
                                            "lighter_background"
                                        },
                                    )))
                                    .on_click(cx.listener(move |s, _, window, cx| {
                                        window.focus(&s.focus);
                                        if source_mode {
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
                                    .text_color(this.theme.color(
                                        if line.trim_start().starts_with("//") {
                                            "muted"
                                        } else {
                                            "foreground"
                                        },
                                    ))
                                    .child(java_line(&line, &this.theme)),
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
        .border_1()
        .border_color(self.theme.color("selection"))
        .with_horizontal_sizing_behavior(ListHorizontalSizingBehavior::Unconstrained)
        .track_scroll(self.editor_scroll.clone())
        .flex_1()
        .min_h_0()
        .font_family(self.theme.font.clone())
        .text_size(px(14. * self.text_zoom))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[::core::prelude::v1::test]
    fn parse_inspection_output() {
        assert_eq!(
            parse_locals(
                "Method arguments:\nargs = instance of java.lang.String[0] (id=452)\nLocal variables:\ncount = 7\nmain[1] "
            )[1],
            ("count".into(), "7".into())
        );
        assert_eq!(
            parse_stack("  [1] Demo.main (Demo.java:6)\nmain[1] "),
            vec![(1, "Demo.main (Demo.java:6)".into())]
        );
        assert_eq!(
            parse_threads("  (java.lang.Thread)1 main running (at breakpoint)"),
            vec![("1".into(), "main running (at breakpoint)".into())]
        );
    }
}

use super::*;

fn menu_commands(name: &str) -> Vec<(&'static str, &'static str, &'static str)> {
    match name {
        "File" => vec![
            ("Quick open file…", "quick-open", "Ctrl P"),
            ("Open file…", "path", "Ctrl O"),
            ("Open path…", "source-path", ""),
            ("Find in file…", "find", "Ctrl F"),
            ("Go to line…", "goto", "Ctrl G"),
            ("Disassemble class", "disasm", ""),
        ],
        "Window" => vec![("Reset to default panels", "layout", "")],
        "Panel" => vec![
            ("Watch", "panel:Watch", ""),
            ("Locals", "panel:Locals", ""),
            ("Output", "panel:Output", ""),
            ("Breakpoints", "panel:Breakpoints", ""),
            ("Call Stack", "bottom:Call Stack", ""),
            ("Threads", "bottom:Threads", ""),
        ],
        "Tab" => vec![
            ("Source", "editor:Source", ""),
            ("Disassembly", "disasm", ""),
            ("Native Assembly", "native-pane", ""),
            ("Visualizer", "editor:Visualizer", ""),
        ],
        "Targets" => vec![
            ("Use open file as target", "use-current-file", ""),
            ("Launch Java", "java-launch", ""),
            ("Launch native JIT", "native-launch", ""),
            ("Attach to JVM…", "attach", ""),
            ("Paths & attach options…", "setup", ""),
        ],
        "Control" => vec![
            ("Run / Continue", "cont", "F5"),
            ("Restart", "launch", ""),
            ("Halt", "suspend", "F6"),
            ("Kill session", "end", ""),
            ("Step Back", "step-back", "Shift F10"),
            ("Step Over", "next", "F10"),
            ("Step Into", "step", "F11"),
            ("Step Instruction", "stepi", "Ctrl F11"),
            ("Step Out", "step up", "Shift F11"),
            ("Step Out of Loop", "step out-loop", "Alt F10"),
            ("Run / Jump to Line (Alt+Click line)", "noop", "Alt Click"),
        ],
        _ => vec![("Debugger command help", "debugger-help", "")],
    }
}
impl Debugger {
    fn mode_pill(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let is_java = self.effective_launch_is_java();
        let active_bg = self.theme.color("selection");
        let hover_bg = self.theme.color("lighter_background");
        div()
            .flex()
            .items_center()
            .h(px(24.))
            .p(px(2.))
            .rounded(px(5.))
            .bg(self.theme.color("background"))
            .border_1()
            .border_color(self.theme.color("border"))
            .text_xs()
            .child(
                div()
                    .id("mode-pill-java")
                    .px_2()
                    .h_full()
                    .flex()
                    .items_center()
                    .rounded(px(3.))
                    .cursor_pointer()
                    .when(is_java, |s| {
                        s.bg(active_bg).text_color(self.theme.color("foreground"))
                    })
                    .when(!is_java, |s| {
                        s.text_color(self.theme.color("muted"))
                            .hover(move |s| s.bg(hover_bg))
                    })
                    .child("Java")
                    .on_click(cx.listener(|s, _, _, cx| {
                        s.act("mode-java", cx);
                        cx.notify();
                    })),
            )
            .child(
                div()
                    .id("mode-pill-native")
                    .px_2()
                    .h_full()
                    .flex()
                    .items_center()
                    .rounded(px(3.))
                    .cursor_pointer()
                    .when(!is_java, |s| {
                        s.bg(active_bg).text_color(self.theme.color("foreground"))
                    })
                    .when(is_java, |s| {
                        s.text_color(self.theme.color("muted"))
                            .hover(move |s| s.bg(hover_bg))
                    })
                    .child("Native")
                    .on_click(cx.listener(|s, _, _, cx| {
                        s.act("mode-native", cx);
                        cx.notify();
                    })),
            )
    }

    pub(super) fn rad_menu_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let menu_open = self.menu.is_some();
        div()
            .h(px(36.))
            .flex_shrink_0()
            .px_2()
            .flex()
            .items_center()
            .bg(self.theme.color("dark_background"))
            .border_b_1()
            .border_color(self.theme.color("border"))
            .child(
                div().flex_1().min_w_0().flex().items_center().children(
                    [
                        "File", "Window", "Panel", "Tab", "Targets", "Control", "Help",
                    ]
                    .map(|name| {
                        div()
                            .id(name)
                            .px_2()
                            .h(px(26.))
                            .flex()
                            .items_center()
                            .cursor_pointer()
                            .rounded(px(4.))
                            .text_xs()
                            .bg(self.theme.color(if self.menu == Some(name) {
                                "selection"
                            } else {
                                "dark_background"
                            }))
                            .hover(|s| s.bg(self.theme.color("lighter_background")))
                            .child(name)
                            .on_hover(cx.listener(move |s, hovered, _, cx| {
                                if *hovered && menu_open && s.menu != Some(name) {
                                    s.menu = Some(name);
                                    cx.notify();
                                }
                            }))
                            .on_click(cx.listener(move |s, _, _, cx| {
                                s.menu = if s.menu == Some(name) {
                                    None
                                } else {
                                    Some(name)
                                };
                                cx.notify();
                            }))
                    }),
                ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .child(self.control("play", "", "cont", cx))
                    .child(self.control("refresh", "", "launch", cx))
                    .child(self.control("pause", "", "suspend", cx))
                    .child(self.control("stop", "", "end", cx))
                    .child(
                        div()
                            .w(px(1.))
                            .h(px(16.))
                            .mx_1()
                            .bg(self.theme.color("border")),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .child(self.control("back", "", "step-back", cx))
                    .child(self.control("over", "", "next", cx))
                    .child(self.control("into", "", "step", cx))
                    .child(self.control("out", "", "step up", cx))
                    .child(self.control("return-code", "", "step out-loop", cx))
                    .when_some(
                        self.history
                            .is_replaying()
                            .then(|| self.history.position())
                            .flatten(),
                        |bar, (pos, total)| {
                            bar.child(
                                div()
                                    .id("history-live-pill")
                                    .ml_2()
                                    .h(px(22.))
                                    .px_2()
                                    .rounded(px(4.))
                                    .border_1()
                                    .border_color(self.theme.color("orange"))
                                    .bg(blend(
                                        self.theme.color("background"),
                                        self.theme.color("orange"),
                                        0.18,
                                    ))
                                    .hover(|s| {
                                        s.bg(blend(
                                            self.theme.color("background"),
                                            self.theme.color("orange"),
                                            0.30,
                                        ))
                                    })
                                    .cursor_pointer()
                                    .flex()
                                    .items_center()
                                    .gap_1()
                                    .text_xs()
                                    .text_color(self.theme.color("orange"))
                                    .child(format!("History {pos}/{total}"))
                                    .child(
                                        div()
                                            .text_color(self.theme.color("foreground"))
                                            .child("Live"),
                                    )
                                    .on_click(cx.listener(|s, _, _, cx| {
                                        s.act("history-live", cx);
                                        cx.notify();
                                    })),
                            )
                        },
                    ),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .justify_end()
                    .gap_2()
                    .px_2()
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_xs()
                            .text_color(self.theme.color("muted"))
                            .child(self.value(2, cx)),
                    )
                    .child(self.mode_pill(cx)),
            )
    }
    pub(super) fn rad_menu_popup(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let menu = self.menu.unwrap_or("File");
        let position = match menu {
            "File" => 8.,
            "Window" => 44.,
            "Panel" => 100.,
            "Tab" => 148.,
            "Targets" => 182.,
            "Control" => 242.,
            _ => 300.,
        };
        div()
            .id("menu-backdrop")
            .absolute()
            .inset_0()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|s, _, _, cx| {
                    s.menu = None;
                    cx.notify();
                }),
            )
            .child(
                div()
                    .id("menu-popup")
                    .absolute()
                    .top(px(35.))
                    .left(px(position))
                    .w(px(250.))
                    .p_1()
                    .rounded(px(6.))
                    .border_1()
                    .border_color(self.theme.color("border"))
                    .bg(self.theme.color("dark_background"))
                    .shadow_lg()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| {
                        cx.stop_propagation();
                    })
                    .children(menu_commands(menu).into_iter().enumerate().map(
                        |(i, (label, action, key))| {
                            div()
                                .id(("menu-command", i))
                                .h(px(28.))
                                .px_3()
                                .flex()
                                .items_center()
                                .justify_between()
                                .cursor_pointer()
                                .rounded(px(4.))
                                .text_xs()
                                .hover(|s| s.bg(self.theme.color("selection")))
                                .child(label)
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(self.theme.color("muted"))
                                        .child(key),
                                )
                                .on_click(cx.listener(move |s, _, window, cx| {
                                    s.menu = None;
                                    if action == "quick-open" {
                                        s.show_quick_open(cx);
                                    } else if action == "find" {
                                        s.open_find(window, cx);
                                    } else if action == "goto" {
                                        s.open_goto(window, cx);
                                    } else if let Some(panel) = action.strip_prefix("panel:") {
                                        s.inspector_tab = panel.into();
                                        if let Some(tab) = dock::Tab::from_label(panel) {
                                            s.layout.activate(tab);
                                            s.persist_layout();
                                        }
                                    } else if let Some(panel) = action.strip_prefix("bottom:") {
                                        s.bottom_tab = panel.into();
                                        if let Some(tab) = dock::Tab::from_label(panel) {
                                            s.layout.activate(tab);
                                            s.persist_layout();
                                        }
                                        if panel == "Threads" {
                                            s.inspect("threads");
                                        }
                                    } else if let Some(tab) = action.strip_prefix("editor:") {
                                        s.tab = tab.into();
                                        if let Some(tab) = dock::Tab::from_label(tab) {
                                            s.layout.activate(tab);
                                            s.persist_layout();
                                        }
                                    } else if action == "noop" {
                                    } else if action == "debugger-help" {
                                        s.inspector_tab = "Output".into();
                                        s.layout.activate(dock::Tab::Output);
                                        s.persist_layout();
                                        s.send("help");
                                    } else {
                                        s.act(action, cx);
                                    }
                                    cx.notify();
                                }))
                        },
                    ))
                    .with_animation(
                        SharedString::from(format!("menu-{menu}")),
                        Animation::new(Duration::from_millis(90)).with_easing(ease_out_quint()),
                        |s, t| s.opacity(t).mt(px(-3. * (1. - t))),
                    ),
            )
    }
    pub(super) fn rad_targets(&self, _height: f32, cx: &mut Context<Self>) -> impl IntoElement {
        let target_main = self.value(2, cx);
        let target_differs = !self.source_class.is_empty() && self.source_class != target_main;
        let mode_label = if self.native.finished {
            "Finished"
        } else if self.native.session.is_some() {
            "Native"
        } else if self.session.is_some() {
            "Java"
        } else if self.effective_launch_is_java() {
            "Java"
        } else {
            "Native"
        };
        let classpath_preview = self.value(0, cx);
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .min_w_0()
            .bg(self.theme.color("background"))
            .child(
                div()
                    .id("targets-content")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .child(
                        div()
                            .h(px(34.))
                            .px_2()
                            .flex()
                            .items_center()
                            .gap_2()
                            .bg(self.theme.color("lighter_background"))
                            .border_b_1()
                            .border_color(self.theme.color("subtle_border"))
                            .child(self.control("play", "Run", "target-run", cx))
                            .child(
                                div()
                                    .min_w_0()
                                    .flex_1()
                                    .truncate()
                                    .text_xs()
                                    .child(target_main),
                            )
                            .when(target_differs, |s| {
                                s.child(self.control(
                                    "target",
                                    "Use file",
                                    "use-current-file",
                                    cx,
                                ))
                            })
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(self.theme.color("muted"))
                                    .child(mode_label),
                            ),
                    )
                    .child(
                        div()
                            .p_2()
                            .flex()
                            .flex_col()
                            .gap_2()
                            .child(
                                div()
                                    .child(self.heading("Main class"))
                                    .child(self.fields[2].clone()),
                            )
                            .child(
                                div()
                                    .child(self.heading("Program arguments"))
                                    .child(self.fields[8].clone()),
                            )
                            .child(
                                div()
                                    .id("target-config")
                                    .h(px(24.))
                                    .px_1()
                                    .rounded(px(4.))
                                    .flex()
                                    .items_center()
                                    .gap_1()
                                    .cursor_pointer()
                                    .hover(|s| s.bg(self.theme.color("lighter_background")))
                                    .child(
                                        self.icon(if self.setup {
                                            "chevron-down"
                                        } else {
                                            "chevron-right"
                                        })
                                        .size(px(12.))
                                        .text_color(self.theme.color("muted")),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(self.theme.color("muted"))
                                            .child("Paths & Launch"),
                                    )
                                    .when(!self.setup && !classpath_preview.is_empty(), |s| {
                                        s.child(
                                            div()
                                                .min_w_0()
                                                .flex_1()
                                                .truncate()
                                                .text_xs()
                                                .text_color(self.theme.color("muted"))
                                                .child(format!("({classpath_preview})")),
                                        )
                                    })
                                    .on_click(cx.listener(|s, _, _, cx| {
                                        s.setup = !s.setup;
                                        cx.notify();
                                    })),
                            )
                            .when(self.setup, |s| {
                                s.child(
                                    div()
                                        .pl_2()
                                        .border_l_1()
                                        .border_color(self.theme.color("subtle_border"))
                                        .flex()
                                        .flex_col()
                                        .gap_2()
                                        .child(
                                            div()
                                                .child(self.heading("Classpath"))
                                                .child(self.fields[0].clone()),
                                        )
                                        .child(
                                            div()
                                                .child(self.heading("Source path"))
                                                .child(self.fields[1].clone()),
                                        )
                                        .child(
                                            div()
                                                .pt_1()
                                                .flex()
                                                .items_center()
                                                .gap_1()
                                                .child(self.control(
                                                    "play",
                                                    "Java",
                                                    "java-launch",
                                                    cx,
                                                ))
                                                .child(self.control(
                                                    "code",
                                                    "Native",
                                                    "native-launch",
                                                    cx,
                                                ))
                                                .child(self.control(
                                                    "link",
                                                    "Attach",
                                                    "attach",
                                                    cx,
                                                )),
                                        ),
                                )
                            }),
                    ),
            )
    }
    pub(super) fn rad_output(&self, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .child(
                uniform_list(
                    "console",
                    self.log_lines.len(),
                    cx.processor(|s, range: std::ops::Range<usize>, _, _| {
                        range
                            .map(|i| {
                                let line = s.log_lines.get(i).cloned().unwrap_or_default();
                                div()
                                    .h(px(18.))
                                    .px_2()
                                    .text_xs()
                                    .whitespace_nowrap()
                                    .child(line)
                            })
                            .collect::<Vec<_>>()
                    }),
                )
                .track_scroll(self.console_scroll.clone())
                .flex_1()
                .min_h_0()
                .py_1(),
            )
            .child(
                div()
                    .p_1()
                    .flex()
                    .items_center()
                    .gap_1()
                    .border_t_1()
                    .border_color(self.theme.color("subtle_border"))
                    .child(self.icon("terminal").size(px(14.)))
                    .child(div().flex_1().min_w_0().child(self.fields[5].clone()))
                    .child(self.control("play", "", "send", cx))
                    .child(self.control("close", "", "clear-console", cx)),
            )
    }
}

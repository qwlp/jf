use super::*;

fn menu_commands(name: &str) -> Vec<(&'static str, &'static str, &'static str)> {
    match name {
        "File" => vec![
            ("Open file…", "path", "Ctrl O"),
            ("Open path…", "source-path", ""),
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
        ],
        "Targets" => vec![
            ("Launch Java", "java-launch", ""),
            ("Launch native JIT", "native-launch", ""),
            ("Attach to JVM…", "attach", ""),
            ("Configure target…", "setup", ""),
        ],
        "Control" => vec![
            ("Run / Continue", "cont", "F5"),
            ("Restart", "launch", ""),
            ("Halt", "suspend", "F6"),
            ("Kill session", "end", ""),
            ("Step Over", "next", "F10"),
            ("Step Into", "step", "F11"),
            ("Step Instruction", "stepi", "Ctrl F11"),
            ("Step Out", "step up", "Shift F11"),
        ],
        _ => vec![("Debugger command help", "debugger-help", "")],
    }
}
impl Debugger {
    pub(super) fn rad_menu_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .h(px(35.))
            .flex_shrink_0()
            .px_2()
            .flex()
            .items_center()
            .bg(self.theme.color("dark_background"))
            .border_b_1()
            .border_color(self.theme.color("selection"))
            .child(
                div().flex_1().min_w_0().flex().items_center().children(
                    [
                        "File", "Window", "Panel", "Tab", "Targets", "Control", "Help",
                    ]
                    .map(|name| {
                        div()
                            .id(name)
                            .px_2()
                            .h(px(28.))
                            .flex()
                            .items_center()
                            .cursor_pointer()
                            .rounded(px(3.))
                            .bg(self.theme.color(if self.menu == Some(name) {
                                "selection"
                            } else {
                                "dark_background"
                            }))
                            .hover(|s| s.bg(self.theme.color("lighter_background")))
                            .child(name)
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
                    .child(div().w(px(8.))),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .child(self.control("over", "", "next", cx))
                    .child(self.control("into", "", "step", cx))
                    .child(self.control("out", "", "step up", cx)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .justify_end()
                    .px_3()
                    .text_color(self.theme.color("muted"))
                    .child(if self.native.session.is_some() || self.native.finished {
                        format!("Native · {}", self.value(2, cx))
                    } else {
                        self.value(2, cx)
                    }),
            )
    }
    pub(super) fn rad_menu_popup(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let menu = self.menu.unwrap_or("File");
        let position = match menu {
            "File" => 8.,
            "Window" => 48.,
            "Panel" => 108.,
            "Tab" => 160.,
            "Targets" => 195.,
            "Control" => 259.,
            _ => 323.,
        };
        div()
            .id("menu-popup")
            .absolute()
            .top(px(34.))
            .left(px(position))
            .w(px(250.))
            .p_1()
            .rounded(px(4.))
            .border_1()
            .border_color(self.theme.color("selection"))
            .bg(self.theme.color("dark_background"))
            .shadow_lg()
            .children(menu_commands(menu).into_iter().enumerate().map(
                |(i, (label, action, key))| {
                    div()
                        .id(("menu-command", i))
                        .h(px(30.))
                        .px_3()
                        .flex()
                        .items_center()
                        .justify_between()
                        .cursor_pointer()
                        .rounded(px(2.))
                        .hover(|s| s.bg(self.theme.color("selection")))
                        .child(label)
                        .child(
                            div()
                                .text_xs()
                                .text_color(self.theme.color("muted"))
                                .child(key),
                        )
                        .on_click(cx.listener(move |s, _, _, cx| {
                            s.menu = None;
                            if let Some(panel) = action.strip_prefix("panel:") {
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
                Animation::new(Duration::from_millis(100)).with_easing(ease_out_quint()),
                |s, t| s.opacity(t).mt(px(-3. * (1. - t))),
            )
    }
    pub(super) fn rad_targets(&self, _height: f32, cx: &mut Context<Self>) -> impl IntoElement {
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
                    .border_1()
                    .border_color(self.theme.color("selection"))
                    .child(
                        div()
                            .id("target-config")
                            .h(px(32.))
                            .px_2()
                            .flex()
                            .items_center()
                            .gap_2()
                            .bg(self.theme.color("lighter_background"))
                            .cursor_pointer()
                            .child(self.icon("play").text_color(self.theme.color("green")))
                            .child(div().min_w_0().flex_1().truncate().child(self.value(2, cx)))
                            .child(div().text_xs().text_color(self.theme.color("muted")).child(
                                if self.native.finished {
                                    "Finished"
                                } else if self.native.session.is_some() {
                                    "Native"
                                } else {
                                    "Java"
                                },
                            ))
                            .on_click(cx.listener(|s, _, _, cx| {
                                s.setup = !s.setup;
                                cx.notify();
                            })),
                    )
                    .when(self.setup, |s| {
                        s.child(
                            div()
                                .p_2()
                                .flex()
                                .flex_col()
                                .gap_2()
                                .children((0..3).map(|i| {
                                    div()
                                        .child(self.heading(
                                            [
                                                "Classpath",
                                                "Source path",
                                                "Main class / attach address",
                                            ][i],
                                        ))
                                        .child(self.fields[i].clone())
                                })),
                        )
                    })
                    .when(!self.setup, |s| {
                        s.child(
                            div()
                                .px_3()
                                .py_2()
                                .text_xs()
                                .text_color(self.theme.color("muted"))
                                .child(format!("Classpath  {}", self.value(0, cx))),
                        )
                    }),
            )
    }
    pub(super) fn rad_output(&self, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .border_1()
            .border_color(self.theme.color("selection"))
            .child(
                div()
                    .id("console")
                    .flex_1()
                    .min_h_0()
                    .overflow_scroll()
                    .p_2()
                    .text_xs()
                    .children(
                        self.log
                            .lines()
                            .rev()
                            .take(100)
                            .collect::<Vec<_>>()
                            .into_iter()
                            .rev()
                            .map(|l| div().min_h(px(18.)).child(l.to_owned())),
                    ),
            )
            .child(
                div()
                    .p_1()
                    .flex()
                    .items_center()
                    .gap_1()
                    .border_t_1()
                    .border_color(self.theme.color("selection"))
                    .child(self.icon("terminal"))
                    .child(div().flex_1().min_w_0().child(self.fields[5].clone()))
                    .child(self.control("play", "", "send", cx)),
            )
    }
}

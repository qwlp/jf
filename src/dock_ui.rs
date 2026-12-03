use super::*;
use dock::{Axis, Edge, Node, Tab};
#[derive(Clone, Copy)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}
#[derive(Clone, Copy)]
struct DraggedTab {
    tab: Tab,
}
struct TabPreview {
    label: String,
    theme: Theme,
}
impl Render for TabPreview {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .px_3()
            .py_2()
            .rounded(px(4.))
            .bg(self.theme.color("selection"))
            .text_color(self.theme.color("foreground"))
            .font_family(self.theme.font.clone())
            .child(self.label.clone())
    }
}
impl Debugger {
    pub fn persist_layout(&mut self) {
        if let Some(path) = &self.layout_path {
            if let Err(e) = self.layout.save(path) {
                self.status = format!("Cannot save layout: {e}");
            }
        }
    }
    fn dock_tab(&mut self, pane: u64, tab: Tab, edge: Edge, before: Option<Tab>) {
        if self.layout.move_tab(tab, pane, edge, before) {
            self.focused_dock = self.layout.root.pane_for(tab).unwrap_or(pane);
            self.persist_layout();
        }
        self.dragging_tab = false;
    }
    fn dock_tab_button(
        &self,
        pane: u64,
        tab: Tab,
        active: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let title = if tab == Tab::Source {
            std::path::Path::new(&self.source_path)
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned()
        } else {
            tab.label().into()
        };
        let icon_name = match tab {
            Tab::Source => "file",
            Tab::Disassembly => "code",
            Tab::Visualizer => "object",
            Tab::Targets | Tab::Threads => "link",
            Tab::CallStack => "stack",
            Tab::Output => "terminal",
            Tab::Breakpoints => "bug",
            _ => "eye",
        };
        let focused_active = active && self.focused_dock == pane;
        let bp_count = if tab == Tab::Breakpoints {
            self.breakpoints.len()
        } else {
            0
        };
        let show_unread = tab == Tab::Output && self.output_unread && !active;
        let entity = cx.entity();
        let theme = self.theme.clone();
        let preview = title.clone();
        div()
            .debug_selector(|| format!("tab-{tab:?}"))
            .id(SharedString::from(format!("dock-tab-{pane}-{tab:?}")))
            .h(px(30.))
            .mt(px(4.))
            .mx(px(1.))
            .px_2()
            .flex_shrink_0()
            .max_w(px(240.))
            .flex()
            .items_center()
            .gap(px(5.))
            .rounded_t(px(4.))
            .border_t_1()
            .border_l_1()
            .border_r_1()
            .border_color(self.theme.color(if focused_active {
                "selection"
            } else if active {
                "border"
            } else {
                "subtle_border"
            }))
            .bg(self.theme.color(if active {
                "background"
            } else {
                "dark_background"
            }))
            .text_xs()
            .text_color(
                self.theme
                    .color(if active { "foreground" } else { "muted" }),
            )
            .cursor_grab()
            .hover(|s| s.bg(self.theme.color("lighter_background")))
            .child(self.icon(icon_name).size(px(13.)).text_color(
                self.theme.color(if focused_active {
                    "accent"
                } else if active {
                    "foreground"
                } else {
                    "muted"
                }),
            ))
            .child(div().min_w_0().truncate().child(title))
            .when(bp_count > 0, |s| {
                s.child(
                    div()
                        .px(px(4.))
                        .rounded_full()
                        .bg(self.theme.color("selection"))
                        .text_color(self.theme.color("foreground"))
                        .child(bp_count.to_string()),
                )
            })
            .when(show_unread, |s| {
                s.child(
                    div()
                        .size(px(6.))
                        .rounded_full()
                        .bg(self.theme.color("red")),
                )
            })
            .on_click(cx.listener(move |s, _, _, cx| {
                s.layout.activate(tab);
                s.focused_dock = pane;
                if tab == Tab::Threads {
                    s.inspect("threads");
                } else if tab == Tab::Output {
                    s.output_unread = false;
                } else if tab == Tab::Visualizer {
                    s.request_visualize_active();
                }
                s.persist_layout();
                cx.notify();
            }))
            .on_drag(DraggedTab { tab }, move |_, _, _, cx| {
                entity.update(cx, |s, cx| {
                    s.dragging_tab = true;
                    cx.notify();
                });
                cx.new(|_| TabPreview {
                    label: preview.clone(),
                    theme: theme.clone(),
                })
            })
            .on_drop(cx.listener(move |s, drag: &DraggedTab, _, cx| {
                s.dock_tab(pane, drag.tab, Edge::Center, Some(tab));
                cx.stop_propagation();
                cx.notify();
            }))
            .into_any_element()
    }
    fn drop_zone(
        &self,
        pane: u64,
        edge: Edge,
        label: &'static str,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let accent = self.theme.color("accent");
        div()
            .debug_selector(|| format!("zone-{pane}-{edge:?}"))
            .id(SharedString::from(format!("drop-{pane}-{edge:?}")))
            .flex_1()
            .min_w_0()
            .min_h_0()
            .flex()
            .justify_center()
            .items_center()
            .border_1()
            .border_color(accent)
            .bg(blend(self.theme.color("dark_background"), accent, 0.12))
            .text_color(self.theme.color("foreground"))
            .child(label)
            .drag_over::<DraggedTab>(move |style, _, _, _| style.bg(accent))
            .on_drop(cx.listener(move |s, drag: &DraggedTab, _, cx| {
                s.dock_tab(pane, drag.tab, edge, None);
                cx.stop_propagation();
                cx.notify();
            }))
    }
    fn render_dock_node(&mut self, node: &Node, rect: Rect, cx: &mut Context<Self>) -> AnyElement {
        match node {
            Node::Split {
                id,
                axis,
                ratio,
                first,
                second,
            } => {
                let gap = 5.;
                let horizontal = *axis == Axis::Horizontal;
                let length = if horizontal { rect.w } else { rect.h };
                let first_length = ((length - gap) * ratio).max(0.);
                let second_length = (length - gap - first_length).max(0.);
                let (a, b) = if horizontal {
                    (
                        Rect {
                            w: first_length,
                            ..rect
                        },
                        Rect {
                            x: rect.x + first_length + gap,
                            w: second_length,
                            ..rect
                        },
                    )
                } else {
                    (
                        Rect {
                            h: first_length,
                            ..rect
                        },
                        Rect {
                            y: rect.y + first_length + gap,
                            h: second_length,
                            ..rect
                        },
                    )
                };
                let first = self.render_dock_node(first, a, cx);
                let second = self.render_dock_node(second, b, cx);
                let split = *id;
                let axis = *axis;
                div()
                    .w(px(rect.w))
                    .h(px(rect.h))
                    .min_w_0()
                    .min_h_0()
                    .flex()
                    .when(!horizontal, |s| s.flex_col())
                    .child(first)
                    .child(
                        div()
                            .id(("dock-divider", split))
                            .debug_selector(|| format!("divider-{split}"))
                            .flex_shrink_0()
                            .w(px(if horizontal { gap } else { rect.w }))
                            .h(px(if horizontal { rect.h } else { gap }))
                            .cursor(if horizontal {
                                CursorStyle::ResizeLeftRight
                            } else {
                                CursorStyle::ResizeUpDown
                            })
                            .hover(|s| s.bg(self.theme.color("accent")))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |s, _, _, cx| {
                                    s.split_drag = Some((split, axis, rect));
                                    cx.notify();
                                }),
                            ),
                    )
                    .child(second)
                    .into_any_element()
            }
            Node::Pane { id, tabs, active } => {
                let pane = *id;
                let active = *active;
                let scroll = self.tab_scrolls.entry(pane).or_default().clone();
                let signature = (tabs.clone(), active, rect.w as u32);
                if self.tab_headers.get(&pane) != Some(&signature) {
                    if let Some(index) = tabs.iter().position(|t| *t == active) {
                        scroll.scroll_to_item(index);
                    }
                    self.tab_headers.insert(pane, signature);
                }

                let header = tabs
                    .iter()
                    .map(|tab| self.dock_tab_button(pane, *tab, *tab == active, cx))
                    .collect::<Vec<_>>();
                let content = self.render_dock_content(active, rect, cx);
                let dragging = self.dragging_tab && cx.has_active_drag();
                div()
                    .id(("dock-pane", pane))
                    .w(px(rect.w))
                    .h(px(rect.h))
                    .min_w_0()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .overflow_hidden()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |s, _, _, cx| {
                            s.focused_dock = pane;
                            cx.notify();
                        }),
                    )
                    .child(
                        div()
                            .id(("dock-tabs", pane))
                            .debug_selector(|| format!("header-{pane}"))
                            .track_scroll(&scroll)
                            .w_full()
                            .min_w_0()
                            .h(px(36.))
                            .flex_shrink_0()
                            .flex()
                            .items_end()
                            .overflow_x_scroll()
                            .overflow_y_hidden()
                            .children(header)
                            .on_drop(cx.listener(move |s, drag: &DraggedTab, _, cx| {
                                s.dock_tab(pane, drag.tab, Edge::Center, None);
                                cx.stop_propagation();
                                cx.notify();
                            })),
                    )
                    .child(
                        div()
                            .relative()
                            .flex_1()
                            .min_w_0()
                            .min_h_0()
                            .flex()
                            .flex_col()
                            .overflow_hidden()
                            .rounded_b(px(4.))
                            .border_1()
                            .border_color(self.theme.color(if self.focused_dock == pane {
                                "border"
                            } else {
                                "subtle_border"
                            }))
                            .bg(self.theme.color("background"))
                            .child(content)
                            .when(dragging, |s| {
                                s.child(
                                    div()
                                        .absolute()
                                        .size_full()
                                        .p_2()
                                        .flex()
                                        .flex_col()
                                        .gap_1()
                                        .child(div().h(relative(0.22)).flex().child(
                                            self.drop_zone(pane, Edge::Top, "Split above", cx),
                                        ))
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_h_0()
                                                .flex()
                                                .gap_1()
                                                .child(div().w(relative(0.22)).flex().child(
                                                    self.drop_zone(pane, Edge::Left, "←", cx),
                                                ))
                                                .child(self.drop_zone(
                                                    pane,
                                                    Edge::Center,
                                                    "Add tab here",
                                                    cx,
                                                ))
                                                .child(div().w(relative(0.22)).flex().child(
                                                    self.drop_zone(pane, Edge::Right, "→", cx),
                                                )),
                                        )
                                        .child(div().h(relative(0.22)).flex().child(
                                            self.drop_zone(pane, Edge::Bottom, "Split below", cx),
                                        )),
                                )
                            }),
                    )
                    .into_any_element()
            }
        }
    }
    pub(super) fn open_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.search_open = true;
        self.goto_open = false;
        self.layout.activate(dock::Tab::Source);
        window.focus(&self.search_input.focus_handle(cx));
        self.update_search_matches(cx);
        cx.notify();
    }
    pub(super) fn open_goto(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.goto_open = true;
        self.search_open = false;
        self.layout.activate(dock::Tab::Source);
        self.goto_input
            .update(cx, |input, cx| input.set_content("", cx));
        window.focus(&self.goto_input.focus_handle(cx));
        cx.notify();
    }
    fn source_file_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let can_back = self.nav_index > 0;
        let can_forward = self.nav_index + 1 < self.nav_history.len();
        let can_close = self.open_files.len() > 1;
        let paused_outer = self
            .current_location
            .as_ref()
            .and_then(|l| l.class.split('$').next())
            .map(str::to_owned);
        let mut name_counts: BTreeMap<String, usize> = BTreeMap::new();
        for buf in &self.open_files {
            let name = std::path::Path::new(&buf.path)
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned();
            *name_counts.entry(name).or_insert(0) += 1;
        }
        let tabs: Vec<_> = self
            .open_files
            .iter()
            .enumerate()
            .map(|(i, buf)| {
                let p = std::path::Path::new(&buf.path);
                let name = p
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned();
                let label = if name_counts.get(&name).copied().unwrap_or(0) > 1 {
                    let parent = p
                        .parent()
                        .and_then(|d| d.file_name())
                        .map(|s| s.to_string_lossy().into_owned())
                        .unwrap_or_default();
                    if parent.is_empty() {
                        name
                    } else {
                        format!("{parent}/{name}")
                    }
                } else {
                    name
                };
                let is_active = i == self.active_file;
                let has_exec = paused_outer.as_deref() == Some(buf.class.as_str());
                let full_path = buf.path.clone();
                let theme = self.theme.clone();
                div()
                    .id(("source-file-tab", i))
                    .debug_selector(move || format!("source-file-tab-{i}"))
                    .h(px(26.))
                    .px_2()
                    .flex_shrink_0()
                    .max_w(px(220.))
                    .flex()
                    .items_center()
                    .gap(px(5.))
                    .rounded(px(4.))
                    .cursor_pointer()
                    .text_xs()
                    .bg(self.theme.color(if is_active {
                        "lighter_background"
                    } else {
                        "dark_background"
                    }))
                    .text_color(self.theme.color(if is_active {
                        "foreground"
                    } else {
                        "muted"
                    }))
                    .hover(|s| s.bg(self.theme.color("selection")))
                    .when(has_exec, |s| {
                        s.child(
                            div()
                                .size(px(6.))
                                .rounded_full()
                                .flex_shrink_0()
                                .bg(self.theme.color("accent")),
                        )
                    })
                    .child(div().min_w_0().truncate().child(label))
                    .when(can_close, |s| {
                        s.child(
                            div()
                                .id(("close-source-tab", i))
                                .debug_selector(move || format!("close-source-tab-{i}"))
                                .size(px(16.))
                                .rounded(px(3.))
                                .flex()
                                .items_center()
                                .justify_center()
                                .hover(|h| h.bg(self.theme.color("background")))
                                .child(
                                    self.icon("close")
                                        .size(px(10.))
                                        .text_color(self.theme.color("muted")),
                                )
                                .on_click(cx.listener(move |s, _, _, cx| {
                                    s.close_source_tab(i, cx);
                                    cx.stop_propagation();
                                    cx.notify();
                                })),
                        )
                    })
                    .tooltip(move |_, cx| {
                        cx.new(|_| Tip {
                            label: full_path.clone(),
                            theme: theme.clone(),
                        })
                        .into()
                    })
                    .on_mouse_down(
                        MouseButton::Middle,
                        cx.listener(move |s, _, _, cx| {
                            s.close_source_tab(i, cx);
                            cx.stop_propagation();
                            cx.notify();
                        }),
                    )
                    .on_click(cx.listener(move |s, _, _, cx| {
                        s.switch_source_tab(i, true, cx);
                        cx.notify();
                    }))
            })
            .collect();

        div()
            .h(px(32.))
            .flex_shrink_0()
            .px_1()
            .flex()
            .items_center()
            .gap_1()
            .bg(self.theme.color("dark_background"))
            .border_b_1()
            .border_color(self.theme.color("subtle_border"))
            .child(
                div()
                    .id("source-nav-back")
                    .size(px(24.))
                    .rounded(px(4.))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .when(can_back, |s| {
                        s.cursor_pointer()
                            .hover(|h| h.bg(self.theme.color("lighter_background")))
                    })
                    .when(!can_back, |s| s.opacity(0.32))
                    .child(self.icon("back").size(px(13.)))
                    .on_click(cx.listener(|s, _, _, cx| {
                        s.nav_back(cx);
                        cx.notify();
                    })),
            )
            .child(
                div()
                    .id("source-nav-forward")
                    .size(px(24.))
                    .rounded(px(4.))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .when(can_forward, |s| {
                        s.cursor_pointer()
                            .hover(|h| h.bg(self.theme.color("lighter_background")))
                    })
                    .when(!can_forward, |s| s.opacity(0.32))
                    .child(self.icon("chevron-right").size(px(13.)))
                    .on_click(cx.listener(|s, _, _, cx| {
                        s.nav_forward(cx);
                        cx.notify();
                    })),
            )
            .child(
                div()
                    .w(px(1.))
                    .h(px(16.))
                    .bg(self.theme.color("subtle_border")),
            )
            .child(
                div()
                    .id("source-file-tabs")
                    .track_scroll(&self.file_tabs_scroll)
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .flex()
                    .items_center()
                    .gap_1()
                    .overflow_x_scroll()
                    .overflow_y_hidden()
                    .children(tabs),
            )
            .child(
                div()
                    .id("source-quick-open-btn")
                    .debug_selector(|| "source-quick-open-btn".into())
                    .size(px(24.))
                    .rounded(px(4.))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .hover(|h| h.bg(self.theme.color("lighter_background")))
                    .child(self.icon("plus").size(px(13.)))
                    .on_click(cx.listener(|s, _, _, cx| {
                        s.show_quick_open(cx);
                    })),
            )
    }

    fn render_dock_content(&mut self, tab: Tab, rect: Rect, cx: &mut Context<Self>) -> AnyElement {
        match tab {
            Tab::Source => {
                self.tab = "Source".into();
                self.editor_width = (rect.w - 2.).max(0.);
                let file_bar = self.source_file_bar(cx).into_any_element();
                let editor = self.source_editor(cx).into_any_element();
                let match_label = if self.search_matches.is_empty() {
                    if self.search_input.read(cx).content.is_empty() {
                        String::new()
                    } else {
                        "0 matches".into()
                    }
                } else {
                    format!("{} / {}", self.search_cursor + 1, self.search_matches.len())
                };
                div()
                    .flex_1()
                    .min_h_0()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(file_bar)
                    .when(self.path_open, |s| {
                        s.child(
                            div()
                                .p_1()
                                .flex()
                                .items_center()
                                .gap_1()
                                .border_b_1()
                                .border_color(self.theme.color("subtle_border"))
                                .child(div().flex_1().min_w_0().child(self.fields[6].clone()))
                                .child(self.control("file", "Load", "open", cx)),
                        )
                    })
                    .when(self.search_open, |s| {
                        s.child(
                            div()
                                .p_1()
                                .px_2()
                                .flex()
                                .items_center()
                                .gap_1()
                                .bg(self.theme.color("dark_background"))
                                .border_b_1()
                                .border_color(self.theme.color("subtle_border"))
                                .child(
                                    self.icon("search")
                                        .size(px(14.))
                                        .text_color(self.theme.color("muted")),
                                )
                                .child(div().flex_1().min_w_0().child(self.search_input.clone()))
                                .when(!match_label.is_empty(), |bar| {
                                    bar.child(
                                        div()
                                            .px_1()
                                            .text_xs()
                                            .text_color(self.theme.color("muted"))
                                            .child(match_label),
                                    )
                                })
                                .child(
                                    div()
                                        .id("search-prev")
                                        .p_1()
                                        .rounded(px(3.))
                                        .cursor_pointer()
                                        .hover(|s| s.bg(self.theme.color("selection")))
                                        .child(self.icon("up").size(px(13.)))
                                        .on_click(cx.listener(|s, _, _, cx| {
                                            s.step_search(false);
                                            cx.notify();
                                        })),
                                )
                                .child(
                                    div()
                                        .id("search-next")
                                        .p_1()
                                        .rounded(px(3.))
                                        .cursor_pointer()
                                        .hover(|s| s.bg(self.theme.color("selection")))
                                        .child(self.icon("chevron-down").size(px(13.)))
                                        .on_click(cx.listener(|s, _, _, cx| {
                                            s.step_search(true);
                                            cx.notify();
                                        })),
                                )
                                .child(
                                    div()
                                        .id("search-close")
                                        .p_1()
                                        .rounded(px(3.))
                                        .cursor_pointer()
                                        .hover(|s| s.bg(self.theme.color("selection")))
                                        .child(self.icon("close").size(px(12.)))
                                        .on_click(cx.listener(|s, _, window, cx| {
                                            s.search_open = false;
                                            window.focus(&s.focus);
                                            cx.notify();
                                        })),
                                ),
                        )
                    })
                    .when(self.goto_open, |s| {
                        s.child(
                            div()
                                .p_1()
                                .px_2()
                                .flex()
                                .items_center()
                                .gap_2()
                                .bg(self.theme.color("dark_background"))
                                .border_b_1()
                                .border_color(self.theme.color("subtle_border"))
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(self.theme.color("muted"))
                                        .child("Go to line"),
                                )
                                .child(div().flex_1().min_w_0().child(self.goto_input.clone()))
                                .child(
                                    div()
                                        .id("goto-close")
                                        .p_1()
                                        .rounded(px(3.))
                                        .cursor_pointer()
                                        .hover(|s| s.bg(self.theme.color("selection")))
                                        .child(self.icon("close").size(px(12.)))
                                        .on_click(cx.listener(|s, _, window, cx| {
                                            s.goto_open = false;
                                            window.focus(&s.focus);
                                            cx.notify();
                                        })),
                                ),
                        )
                    })
                    .child(editor)
                    .child(
                        div()
                            .h(px(22.))
                            .flex_shrink_0()
                            .px_2()
                            .flex()
                            .items_center()
                            .border_t_1()
                            .border_color(self.theme.color("subtle_border"))
                            .text_xs()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_color(self.theme.color("muted"))
                            .child(self.source_path.clone()),
                    )
                    .into_any_element()
            }
            Tab::Disassembly => {
                self.disasm_width = (rect.w - 2.).max(0.);
                self.disassembly_pane(0., cx).into_any_element()
            }
            Tab::NativeAssembly => self.native_pane(cx).into_any_element(),
            Tab::Visualizer => self.visualizer_pane(cx).into_any_element(),
            Tab::Targets => self.rad_targets(0., cx).into_any_element(),
            Tab::Locals | Tab::Watch => {
                self.inspector_tab = tab.label().into();
                let previous = self.sidebar_width;
                self.sidebar_width = rect.w;
                let result = self.value_table(cx).into_any_element();
                self.sidebar_width = previous;
                result
            }
            Tab::Output => self.rad_output(cx).into_any_element(),
            Tab::Breakpoints => self.breakpoint_table(cx).into_any_element(),
            Tab::CallStack => self.dock_stack(cx),
            Tab::Threads => self.dock_threads(cx),
        }
    }
    fn dock_stack(&self, cx: &mut Context<Self>) -> AnyElement {
        div()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .flex()
            .flex_col()
            .child(self.column_header("Frame", "Function / location"))
            .child(
                div()
                    .id("stack-list")
                    .flex_1()
                    .min_h_0()
                    .overflow_scroll()
                    .when(self.java_stack.is_empty(), |s| {
                        s.child(
                            div()
                                .p_5()
                                .flex()
                                .flex_col()
                                .items_center()
                                .gap_1()
                                .text_xs()
                                .text_color(self.theme.color("muted"))
                                .child(
                                    self.icon("stack")
                                        .size(px(18.))
                                        .text_color(self.theme.color("muted")),
                                )
                                .child("No stack frames"),
                        )
                    })
                    .children(
                        self.java_stack
                            .iter()
                            .cloned()
                            .map(|frame| (frame.index, frame.description))
                            .map(|(index, description)| {
                                div()
                                    .id(("frame", index))
                                    .h(px(27.))
                                    .flex()
                                    .items_center()
                                    .whitespace_nowrap()
                                    .cursor_pointer()
                                    .bg(self.theme.color(if index == self.selected_frame {
                                        "lighter_background"
                                    } else {
                                        "background"
                                    }))
                                    .hover(|s| s.bg(self.theme.color("selection")))
                                    .child(
                                        div()
                                            .w(px(64.))
                                            .flex_shrink_0()
                                            .px_3()
                                            .text_color(self.theme.color("accent"))
                                            .child(format!(
                                                "{} {index}",
                                                if index == self.selected_frame {
                                                    "›"
                                                } else {
                                                    " "
                                                }
                                            )),
                                    )
                                    .child(div().px_3().child(description))
                                    .on_click(cx.listener(move |s, _, _, cx| {
                                        s.select_frame(index);
                                        cx.notify();
                                    }))
                            }),
                    ),
            )
            .into_any_element()
    }
    fn dock_threads(&self, cx: &mut Context<Self>) -> AnyElement {
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .child(self.column_header("Thread ID", "Name / state"))
            .child(
                div()
                    .id("threads-list")
                    .flex_1()
                    .min_h_0()
                    .overflow_scroll()
                    .when(self.java_threads.is_empty(), |s| {
                        s.child(
                            div()
                                .p_5()
                                .flex()
                                .flex_col()
                                .items_center()
                                .gap_1()
                                .text_xs()
                                .text_color(self.theme.color("muted"))
                                .child(
                                    self.icon("link")
                                        .size(px(18.))
                                        .text_color(self.theme.color("muted")),
                                )
                                .child("No active threads"),
                        )
                    })
                    .children(
                        self.java_threads
                            .iter()
                            .cloned()
                            .map(|thread| (thread.id, thread.name))
                            .enumerate()
                            .map(|(i, (id, name))| {
                                let thread = id.clone();
                                div()
                                    .id(("thread", i))
                                    .h(px(27.))
                                    .flex()
                                    .items_center()
                                    .whitespace_nowrap()
                                    .cursor_pointer()
                                    .hover(|s| s.bg(self.theme.color("lighter_background")))
                                    .child(div().w(px(80.)).flex_shrink_0().px_3().child(id))
                                    .child(div().px_3().child(name))
                                    .on_click(cx.listener(move |s, _, _, cx| {
                                        s.send(&format!("thread {thread}"));
                                        s.selected_frame = 1;
                                        cx.notify();
                                    }))
                            }),
                    ),
            )
            .into_any_element()
    }
}

impl Render for Debugger {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.has_active_motion() {
            self.advance_motion();
            if self.has_active_motion() {
                window.request_animation_frame();
            }
        }
        let rect = Rect {
            x: 4.,
            y: 40.,
            w: (f32::from(window.viewport_size().width) - 8.).max(0.),
            h: (f32::from(window.viewport_size().height) - 70.).max(0.),
        };
        let root = self.layout.root.clone();
        let workspace = self.render_dock_node(&root, rect, cx);
        div()
            .relative()
            .track_focus(&self.focus)
            .size_full()
            .flex()
            .flex_col()
            .bg(self.theme.color("dark_background"))
            .text_color(self.theme.color("foreground"))
            .font_family(self.theme.font.clone())
            .text_size(px(14.))
            .on_action(cx.listener(|s, _: &OpenFile, _, cx| {
                s.show_file_picker(cx);
            }))
            .on_action(cx.listener(|s, _: &QuickOpenFile, _, cx| {
                s.show_quick_open(cx);
            }))
            .on_action(cx.listener(|s, _: &CloseSourceTab, _, cx| {
                s.close_source_tab(s.active_file, cx);
                cx.notify();
            }))
            .on_action(cx.listener(|s, _: &NextSourceTab, _, cx| {
                if s.open_files.len() > 1 {
                    let next = (s.active_file + 1) % s.open_files.len();
                    s.switch_source_tab(next, true, cx);
                    cx.notify();
                }
            }))
            .on_action(cx.listener(|s, _: &PrevSourceTab, _, cx| {
                if s.open_files.len() > 1 {
                    let prev = if s.active_file == 0 {
                        s.open_files.len() - 1
                    } else {
                        s.active_file - 1
                    };
                    s.switch_source_tab(prev, true, cx);
                    cx.notify();
                }
            }))
            .on_action(cx.listener(|s, _: &NavBack, _, cx| {
                if s.file_picker.is_none() && s.quick_open.is_none() {
                    s.nav_back(cx);
                    cx.notify();
                }
            }))
            .on_action(cx.listener(|s, _: &NavForward, _, cx| {
                if s.file_picker.is_none() && s.quick_open.is_none() {
                    s.nav_forward(cx);
                    cx.notify();
                }
            }))
            .on_action(cx.listener(|s, _: &FindInFile, window, cx| {
                s.open_find(window, cx);
            }))
            .on_action(cx.listener(|s, _: &FindNext, _, cx| {
                if s.search_open {
                    s.step_search(true);
                    cx.notify();
                }
            }))
            .on_action(cx.listener(|s, _: &FindPrev, _, cx| {
                if s.search_open {
                    s.step_search(false);
                    cx.notify();
                }
            }))
            .on_action(cx.listener(|s, _: &GoToLine, window, cx| {
                s.open_goto(window, cx);
            }))
            .on_action(cx.listener(|s, _: &ConsoleHistoryPrev, window, cx| {
                if s.fields[5].focus_handle(cx).is_focused(window) && !s.console_history.is_empty()
                {
                    let next = match s.console_history_index {
                        None => s.console_history.len() - 1,
                        Some(0) => 0,
                        Some(i) => i - 1,
                    };
                    s.console_history_index = Some(next);
                    let entry = s.console_history[next].clone();
                    s.fields[5].update(cx, |input, cx| input.set_content(&entry, cx));
                    cx.notify();
                }
            }))
            .on_action(cx.listener(|s, _: &ConsoleHistoryNext, window, cx| {
                if s.fields[5].focus_handle(cx).is_focused(window) {
                    if let Some(i) = s.console_history_index {
                        if i + 1 < s.console_history.len() {
                            let next = i + 1;
                            s.console_history_index = Some(next);
                            let entry = s.console_history[next].clone();
                            s.fields[5].update(cx, |input, cx| input.set_content(&entry, cx));
                        } else {
                            s.console_history_index = None;
                            s.fields[5].update(cx, |input, cx| input.set_content("", cx));
                        }
                        cx.notify();
                    }
                }
            }))
            .on_action(cx.listener(|s, _: &ZoomIn, _, cx| {
                s.set_text_zoom(s.text_zoom + 0.1, cx);
            }))
            .on_action(cx.listener(|s, _: &ZoomOut, _, cx| {
                s.set_text_zoom(s.text_zoom - 0.1, cx);
            }))
            .on_action(cx.listener(|s, _: &ResetZoom, _, cx| {
                s.set_text_zoom(1., cx);
            }))
            .child(self.zoom_wheel_listener(cx))
            .on_action(cx.listener(|s, _: &NativeLine, _, cx| {
                if s.native.session.is_some() {
                    s.act("native-line", cx);
                    cx.notify();
                }
            }))
            .on_action(cx.listener(|s, _: &NativeReturn, _, cx| {
                if s.native.session.is_some() {
                    s.act("native-return", cx);
                    cx.notify();
                }
            }))
            .on_action(cx.listener(|s, _: &NativeRunTo, _, cx| {
                if s.native.session.is_some() {
                    s.act("native-run-to", cx);
                    cx.notify();
                }
            }))
            .on_action(cx.listener(|s, _: &Continue, _, cx| {
                if s.session.is_none() && s.native.session.is_none() {
                    s.act("launch", cx);
                } else {
                    s.act("cont", cx);
                }
                cx.notify();
            }))
            .on_action(cx.listener(|s, _: &StepOver, _, cx| {
                s.act("next", cx);
                cx.notify();
            }))
            .on_action(cx.listener(|s, _: &StepInto, _, cx| {
                s.act("step", cx);
                cx.notify();
            }))
            .on_action(cx.listener(|s, _: &StepInstruction, _, cx| {
                s.act("stepi", cx);
                cx.notify();
            }))
            .on_action(cx.listener(|s, _: &StepOut, _, cx| {
                s.act("step up", cx);
                cx.notify();
            }))
            .on_action(cx.listener(|s, _: &StepOutLoop, _, cx| {
                s.act("step out-loop", cx);
                cx.notify();
            }))
            .on_action(cx.listener(|s, _: &StepBack, _, cx| {
                s.act("step-back", cx);
                cx.notify();
            }))
            .on_action(cx.listener(|s, _: &Pause, _, cx| {
                s.act("suspend", cx);
                cx.notify();
            }))
            .on_action(cx.listener(|s, _: &SendCommand, window, cx| {
                if s.search_open && s.search_input.focus_handle(cx).is_focused(window) {
                    s.step_search(true);
                    cx.notify();
                    return;
                }
                if s.goto_open && s.goto_input.focus_handle(cx).is_focused(window) {
                    let raw = s.goto_input.read(cx).content.trim().to_string();
                    if let Ok(line) = raw.parse::<usize>() {
                        s.jump_to_source_line(line);
                        s.goto_open = false;
                        window.focus(&s.focus);
                    }
                    cx.notify();
                    return;
                }
                let action = if s.fields[7].focus_handle(cx).is_focused(window) {
                    if s.native.session.is_some() {
                        "native-method"
                    } else {
                        "native-launch"
                    }
                } else if s.fields[6].focus_handle(cx).is_focused(window) {
                    "open"
                } else if s.fields[4].focus_handle(cx).is_focused(window) {
                    "watch"
                } else if [0, 1, 2, 8]
                    .iter()
                    .any(|&i| s.fields[i].focus_handle(cx).is_focused(window))
                {
                    "launch"
                } else {
                    "send"
                };
                s.act(action, cx);
                cx.notify();
            }))
            .on_action(cx.listener(|s, _: &DismissMenu, window, cx| {
                s.menu = None;
                s.dragging_tab = false;
                if s.search_open || s.goto_open {
                    s.search_open = false;
                    s.goto_open = false;
                    window.focus(&s.focus);
                }
                cx.notify();
            }))
            .on_scroll_wheel(cx.listener(|s, _, _, _| {
                s.scroll_motion = None;
                s.bytecode_scroll_motion = None;
                s.native_scroll_motion = None;
            }))
            .on_mouse_move(cx.listener(|s, event: &MouseMoveEvent, _, cx| {
                if let Some((id, axis, rect)) = s.split_drag {
                    let denom = if axis == Axis::Horizontal { rect.w } else { rect.h };
                    if denom > 1.0 {
                        let ratio = if axis == Axis::Horizontal {
                            (f32::from(event.position.x) - rect.x) / denom
                        } else {
                            (f32::from(event.position.y) - rect.y) / denom
                        };
                        s.layout.resize(id, ratio);
                        cx.notify();
                    }
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|s, _, _, cx| {
                    let mut changed = false;
                    if s.split_drag.take().is_some() {
                        s.persist_layout();
                        changed = true;
                    }
                    if std::mem::take(&mut s.dragging_tab) {
                        changed = true;
                    }
                    if changed {
                        cx.notify();
                    }
                }),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|s, _, _, cx| {
                    let mut changed = false;
                    if s.split_drag.take().is_some() {
                        s.persist_layout();
                        changed = true;
                    }
                    if std::mem::take(&mut s.dragging_tab) {
                        changed = true;
                    }
                    if changed {
                        cx.notify();
                    }
                }),
            )
            .child(self.rad_menu_bar(cx))
            .child(
                div()
                    .p(px(4.))
                    .flex_1()
                    .min_h_0()
                    .min_w_0()
                    .child(workspace),
            )
            .child(self.status_bar(cx))
            .when(self.menu.is_some(), |s| s.child(self.rad_menu_popup(cx)))
            .when(self.file_picker.is_some(), |s| {
                s.child(self.render_file_picker(window, cx))
            })
            .when(self.quick_open.is_some(), |s| {
                s.child(self.render_quick_open(window, cx))
            })
    }
}

#[cfg(test)]
mod interaction_tests {
    use super::*;
    use ::core::prelude::v1::test;
    #[gpui::test]
    fn drag_tabs_between_panes_and_split(cx: &mut TestAppContext) {
        cx.update(|cx| {
            cx.set_global(Theme::load(None));
        });
        let (view, cx) = cx.add_window_view(|_, cx| {
            let mut view = Debugger::new(cx);
            view.layout = dock::Layout::default();
            view.layout_path = None;
            view
        });
        cx.run_until_parked();
        view.update(cx, |s, cx| {
            s.layout.activate(Tab::Breakpoints);
            cx.notify();
        });
        cx.run_until_parked();
        let tab = cx.debug_bounds("tab-Breakpoints").unwrap();
        let header = cx.debug_bounds("header-8").unwrap();
        assert!(
            tab.right() <= header.right() + px(1.),
            "Active tab was clipped"
        );
        let layout_path =
            std::env::temp_dir().join(format!("jf-ui-layout-{}.json", std::process::id()));
        view.update(cx, |s, _| s.layout_path = Some(layout_path.clone()));
        let start = cx
            .debug_bounds("tab-Disassembly")
            .expect("Disassembly tab missing")
            .center();
        cx.simulate_mouse_down(start, MouseButton::Left, Modifiers::default());
        cx.simulate_mouse_move(
            start + point(px(12.), px(0.)),
            Some(MouseButton::Left),
            Modifiers::default(),
        );
        cx.run_until_parked();
        let destination = cx
            .debug_bounds("zone-6-Center")
            .expect("Docking overlay missing")
            .center();
        cx.simulate_mouse_move(destination, Some(MouseButton::Left), Modifiers::default());
        cx.simulate_mouse_up(destination, MouseButton::Left, Modifiers::default());
        cx.run_until_parked();
        view.update(cx, |s, _| {
            assert_eq!(s.layout.root.pane_for(Tab::Disassembly), Some(6));
            assert!(s.layout.validate());
        });
        let start = cx.debug_bounds("tab-Disassembly").unwrap().center();
        cx.simulate_mouse_down(start, MouseButton::Left, Modifiers::default());
        cx.simulate_mouse_move(
            start + point(px(12.), px(0.)),
            Some(MouseButton::Left),
            Modifiers::default(),
        );
        cx.run_until_parked();
        let destination = cx
            .debug_bounds("zone-3-Right")
            .expect("Split target missing")
            .center();
        cx.simulate_mouse_move(destination, Some(MouseButton::Left), Modifiers::default());
        cx.simulate_mouse_up(destination, MouseButton::Left, Modifiers::default());
        cx.run_until_parked();
        view.update(cx, |s, _| {
            assert_ne!(s.layout.root.pane_for(Tab::Disassembly), Some(6));
            assert_eq!(s.layout.root.pane_for(Tab::Source), Some(3));
            assert!(s.layout.validate());
            assert_eq!(s.layout, dock::Layout::load(&layout_path).unwrap());
        });
        let before = view.update(cx, |s, _| match &s.layout.root {
            Node::Split { ratio, .. } => *ratio,
            _ => panic!("Missing root split"),
        });
        let divider = cx.debug_bounds("divider-1").unwrap().center();
        cx.simulate_mouse_down(divider, MouseButton::Left, Modifiers::default());
        cx.simulate_mouse_move(
            divider - point(px(50.), px(0.)),
            Some(MouseButton::Left),
            Modifiers::default(),
        );
        cx.simulate_mouse_up(
            divider - point(px(50.), px(0.)),
            MouseButton::Left,
            Modifiers::default(),
        );
        cx.run_until_parked();
        view.update(cx, |s, _| {
            let after = match &s.layout.root {
                Node::Split { ratio, .. } => *ratio,
                _ => panic!("Missing root split"),
            };
            assert!((before - after).abs() > 0.01);
            assert_eq!(s.layout, dock::Layout::load(&layout_path).unwrap());
        });
        std::fs::remove_file(layout_path).unwrap();
    }
}

impl Debugger {
    fn status_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let error = self.status.contains("error")
            || self.status.starts_with("Cannot")
            || self.status.starts_with("Native debugger:");
        let (icon, role) = if error {
            ("stop", "red")
        } else if self.native.paused || self.current_line.is_some() && self.step_started.is_none() {
            ("pause", "accent")
        } else if self.session.is_some() || self.native.session.is_some() {
            ("play", "green")
        } else {
            ("code", "muted")
        };
        let status = self.status.clone();
        let zoom_pct = (self.text_zoom * 100.).round() as i32;
        let short_file = std::path::Path::new(&self.source_path)
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        div()
            .h(px(26.))
            .flex_shrink_0()
            .px_3()
            .flex()
            .items_center()
            .gap_3()
            .text_xs()
            .bg(self.theme.color("dark_background"))
            .border_t_1()
            .border_color(self.theme.color("border"))
            .child(
                div()
                    .id("debugger-status")
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        self.icon(icon)
                            .size(px(13.))
                            .text_color(self.theme.color(role)),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_color(self.theme.color(if error {
                                "red"
                            } else {
                                "foreground"
                            }))
                            .child(status),
                    ),
            )
            .when(zoom_pct != 100, |bar| {
                bar.child(
                    div()
                        .id("status-zoom")
                        .px_1()
                        .rounded(px(3.))
                        .cursor_pointer()
                        .text_color(self.theme.color("muted"))
                        .hover(|s| s.bg(self.theme.color("lighter_background")))
                        .child(format!("{zoom_pct}%"))
                        .on_click(cx.listener(|s, _, _, cx| {
                            s.set_text_zoom(1., cx);
                        })),
                )
            })
            .when_some(self.current_line, |bar, line| {
                bar.child(
                    div()
                        .id("source-location")
                        .flex()
                        .items_center()
                        .gap_1()
                        .text_color(self.theme.color("muted"))
                        .child(
                            self.icon("into")
                                .size(px(12.))
                                .text_color(self.theme.color("accent")),
                        )
                        .child(format!("{short_file}:{line}")),
                )
            })
    }
}

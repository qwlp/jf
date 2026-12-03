use super::{Node, transport::Request};
use crate::*;

#[derive(Clone)]
enum Row {
    Value(Node, usize, bool),
    More(String, usize, usize, usize),
    Message(String, usize),
}
impl Debugger {
    pub(crate) fn request_value_snapshot(&mut self) {
        if self.session.is_none() || self.current_line.is_none() || self.step_started.is_some() {
            return;
        }
        let context = format!(
            "{}:{}:{:?}",
            self.java_thread,
            self.selected_frame,
            self.current_location
                .as_ref()
                .map(|l| (&l.class, &l.method))
        );
        let epoch = self.inspection.begin(context);
        self.session.as_ref().unwrap().inspect_values(Request {
            epoch,
            thread: self.java_thread.clone(),
            frame: self.selected_frame.saturating_sub(1),
            id: String::new(),
            start: 0,
            watches: Some(self.watches.clone()),
            visualize: false,
        });
    }
    pub(crate) fn request_value_children(&mut self, id: &str, start: usize) {
        if self.inspection.stale || self.current_line.is_none() || self.step_started.is_some() {
            return;
        }
        let Some(session) = &self.session else {
            return;
        };
        if !self.inspection.pending.insert(id.into()) {
            return;
        }
        session.inspect_values(Request {
            epoch: self.inspection.epoch,
            thread: self.java_thread.clone(),
            frame: self.selected_frame.saturating_sub(1),
            id: id.into(),
            start,
            watches: None,
            visualize: false,
        });
    }
    pub(crate) fn toggle_value(&mut self, id: &str) {
        if self.inspection.stale {
            return;
        }
        if self.inspection.expanded.remove(id) {
            return;
        }
        self.inspection.expanded.insert(id.into());
        if !self.inspection.children.contains_key(id) {
            self.request_value_children(id, 0);
        }
    }
    fn value_rows(&self) -> Vec<Row> {
        fn add(s: &Debugger, node: &Node, depth: usize, watch: bool, rows: &mut Vec<Row>) {
            rows.push(Row::Value(node.clone(), depth, watch));
            if !node.expandable || !s.inspection.expanded.contains(&node.id) {
                return;
            }
            if let Some(children) = s.inspection.children.get(&node.id) {
                for child in &children.nodes {
                    add(s, child, depth + 1, false, rows);
                }
                if let Some(error) = &children.error {
                    rows.push(Row::Message(error.clone(), depth + 1));
                } else if children.next < children.total {
                    rows.push(Row::More(
                        node.id.clone(),
                        children.next,
                        children.total,
                        depth + 1,
                    ));
                } else if children.nodes.is_empty() {
                    rows.push(Row::Message("Empty".into(), depth + 1));
                }
            } else {
                rows.push(Row::Message(
                    if s.inspection.stale {
                        "Last snapshot"
                    } else {
                        "Loading…"
                    }
                    .into(),
                    depth + 1,
                ));
            }
        }
        let mut rows = Vec::new();
        if self.inspector_tab == "Watch" {
            for expression in &self.watches {
                if let Some(node) = self
                    .inspection
                    .watches
                    .iter()
                    .find(|n| &n.name == expression)
                {
                    add(self, node, 0, true, &mut rows);
                } else {
                    add(
                        self,
                        &Node {
                            id: format!("watch:{expression}"),
                            name: expression.clone(),
                            summary: if self.inspection.loading {
                                "Loading…"
                            } else {
                                "Waiting for pause"
                            }
                            .into(),
                            ..Default::default()
                        },
                        0,
                        true,
                        &mut rows,
                    );
                }
            }
        } else {
            for node in &self.inspection.locals {
                add(self, node, 0, false, &mut rows);
            }
        }
        rows
    }
    fn format_node_tooltip(node: &Node, previous: Option<String>) -> String {
        let mut tooltip = format!(
            "{}\n{}\nRuntime: {}\nDeclared: {}{}\n{}",
            node.name,
            node.summary,
            node.type_name,
            node.declared_type,
            node.object_id
                .map(|id| format!("\nObject #{id}"))
                .unwrap_or_default(),
            node.detail
        );
        if let Some(previous) = previous {
            tooltip.push_str(&format!("\nBefore: {previous}"));
        }
        tooltip
    }
    fn inspection_cell_lazy(
        &self,
        text: String,
        node: Option<std::rc::Rc<(Node, Option<String>)>>,
        role: &str,
        width: f32,
    ) -> impl IntoElement {
        let theme = self.theme.clone();
        div()
            .id(("inspect-cell", (width * 100.) as usize))
            .w(relative(width))
            .min_w_0()
            .px_2()
            .h_full()
            .flex()
            .items_center()
            .overflow_hidden()
            .text_color(self.theme.color(role))
            .child(div().min_w_0().flex_1().truncate().child(text))
            .when_some(node, |cell, info| {
                cell.tooltip(move |_, cx| {
                    let label = Self::format_node_tooltip(&info.0, info.1.clone());
                    cx.new(|_| Tip {
                        label,
                        theme: theme.clone(),
                    })
                    .into()
                })
            })
    }
    fn inspection_row(&self, row: Row, index: usize, cx: &mut Context<Self>) -> AnyElement {
        match row {
            Row::Value(node, depth, watch) => {
                let id = node.id.clone();
                let selector = id.clone();
                let expanded = self.inspection.expanded.contains(&id);
                let changed = self.inspection.changed.contains(&id);
                let role = match node.kind.as_str() {
                    "error" => "red",
                    "string" => "green",
                    "number" | "boolean" => "orange",
                    "null" | "reference" => "muted",
                    _ if changed => "accent",
                    _ => "foreground",
                };
                let type_name = node
                    .type_name
                    .rsplit('.')
                    .next()
                    .unwrap_or(&node.type_name)
                    .replace('$', ".");
                let previous = changed
                    .then(|| self.inspection.previous_value(&id).map(str::to_owned))
                    .flatten();
                let tip_info = std::rc::Rc::new((node.clone(), previous));
                let name_info = tip_info.clone();
                let theme = self.theme.clone();
                let can_expand = node.expandable;
                let can_visualize = node.expandable && node.kind != "fields";
                let viz_id = node.id.clone();
                let viz_name = node.name.clone();
                let remove = node.name.clone();
                div()
                    .id(("inspection-row", index))
                    .debug_selector(move || format!("inspect-{selector}"))
                    .w_full()
                    .min_w_0()
                    .h(px(28.))
                    .flex()
                    .items_center()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .bg(self.theme.color(if changed {
                        "selection"
                    } else if index % 2 == 0 {
                        "background"
                    } else {
                        "dark_background"
                    }))
                    .hover(|s| s.bg(self.theme.color("lighter_background")))
                    .when(can_expand, |row| row.cursor_pointer())
                    .when(self.inspection.stale, |row| row.opacity(0.55))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .flex()
                            .items_center()
                            .child(
                                div()
                                    .id("inspect-name")
                                    .w(relative(0.40))
                                    .min_w_0()
                                    .h_full()
                                    .flex()
                                    .items_center()
                                    .pl(px(4. + (depth.min(16) * 12) as f32))
                                    .gap_1()
                                    .child(div().w(px(13.)).flex_shrink_0().when(
                                        can_expand,
                                        |cell| {
                                            cell.child(
                                                self.icon(if expanded {
                                                    "chevron-down"
                                                } else {
                                                    "chevron-right"
                                                })
                                                .size(px(12.)),
                                            )
                                        },
                                    ))
                                    .child(
                                        self.icon(match node.kind.as_str() {
                                            "array" | "list" | "linked" | "set" | "optional" => {
                                                "list"
                                            }
                                            "fields" => "settings",
                                            "reference" => "back",
                                            "object" | "map" | "map-one" | "map-array"
                                            | "entry" => "object",
                                            _ => "code",
                                        })
                                        .size(px(13.))
                                        .flex_shrink_0()
                                        .text_color(self.theme.color("muted")),
                                    )
                                    .child(div().min_w_0().flex_1().truncate().child(node.name))
                                    .tooltip(move |_, cx| {
                                        let label = Self::format_node_tooltip(
                                            &name_info.0,
                                            name_info.1.clone(),
                                        );
                                        cx.new(|_| Tip {
                                            label,
                                            theme: theme.clone(),
                                        })
                                        .into()
                                    }),
                            )
                            .child(self.inspection_cell_lazy(
                                node.summary,
                                Some(tip_info.clone()),
                                if changed { "accent" } else { role },
                                0.36,
                            ))
                            .child(self.inspection_cell_lazy(
                                type_name,
                                Some(tip_info),
                                "muted",
                                0.24,
                            )),
                    )
                    .when(can_visualize, |row| {
                        row.child(
                            div()
                                .id(("visualize-node", index))
                                .debug_selector(move || format!("inspect-visualize-{index}"))
                                .w(px(24.))
                                .h_full()
                                .flex_shrink_0()
                                .flex()
                                .items_center()
                                .justify_center()
                                .cursor_pointer()
                                .text_color(self.theme.color("muted"))
                                .hover(|s| {
                                    s.text_color(self.theme.color("accent"))
                                        .bg(self.theme.color("selection"))
                                })
                                .child(self.icon("object").size(px(12.)))
                                .on_click(cx.listener(move |s, _, _, cx| {
                                    s.pin_and_visualize(viz_id.clone(), viz_name.clone());
                                    cx.stop_propagation();
                                    cx.notify();
                                })),
                        )
                    })
                    .when(watch, |row| {
                        row.child(
                            div()
                                .id(("remove-tree-watch", index))
                                .debug_selector(move || format!("inspect-remove-watch-{index}"))
                                .w(px(24.))
                                .h_full()
                                .flex_shrink_0()
                                .flex()
                                .items_center()
                                .justify_center()
                                .cursor_pointer()
                                .child(self.icon("close").size(px(12.)))
                                .on_click(cx.listener(move |s, _, _, cx| {
                                    s.watches.retain(|w| w != &remove);
                                    s.inspection.watches.retain(|n| n.name != remove);
                                    cx.stop_propagation();
                                    cx.notify();
                                })),
                        )
                    })
                    .on_click(cx.listener(move |s, _, _, cx| {
                        if can_expand {
                            s.toggle_value(&id);
                            cx.notify();
                        }
                    }))
                    .into_any_element()
            }
            Row::More(id, next, total, depth) => {
                let waiting = self.inspection.pending.contains(&id);
                div()
                    .id(("inspection-more", index))
                    .debug_selector({
                        let id = id.clone();
                        move || format!("inspect-more-{id}")
                    })
                    .h(px(28.))
                    .pl(px(8. + (depth.min(16) * 12) as f32))
                    .flex()
                    .items_center()
                    .gap_2()
                    .cursor_pointer()
                    .text_color(self.theme.color("muted"))
                    .child(self.icon("plus").size(px(13.)))
                    .child(if waiting {
                        "Loading…".into()
                    } else {
                        format!("{next} / {total}")
                    })
                    .on_click(cx.listener(move |s, _, _, cx| {
                        s.request_value_children(&id, next);
                        cx.notify();
                    }))
                    .into_any_element()
            }
            Row::Message(text, depth) => div()
                .h(px(28.))
                .pl(px(20. + (depth.min(16) * 12) as f32))
                .flex()
                .items_center()
                .text_xs()
                .text_color(self.theme.color("muted"))
                .child(text)
                .into_any_element(),
        }
    }
    pub(crate) fn inspection_table(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let native =
            self.native.session.is_some() || !self.native.code.is_empty() || self.native.finished;
        let rows = if native { vec![] } else { self.value_rows() };
        let empty = rows.is_empty();
        let row_count = rows.len();
        let error = self.inspection.error.clone().or_else(|| {
            if self.inspector_tab == "Locals" {
                self.inspection.locals_error.clone()
            } else {
                None
            }
        });
        div()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .flex()
            .flex_col()
            .bg(self.theme.color("background"))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|s, _, _, cx| {
                    s.focused_pane = "inspector";
                    cx.notify();
                }),
            )
            .child(
                div()
                    .h(px(25.))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .border_b_1()
                    .border_color(self.theme.color("subtle_border"))
                    .text_xs()
                    .text_color(self.theme.color("muted"))
                    .child(self.inspection_cell_lazy(
                        if self.inspector_tab == "Watch" {
                            "Expression"
                        } else {
                            "Name"
                        }
                        .into(),
                        None,
                        "muted",
                        0.40,
                    ))
                    .child(self.inspection_cell_lazy("Value".into(), None, "muted", 0.36))
                    .child(self.inspection_cell_lazy("Type".into(), None, "muted", 0.24)),
            )
            .when(!native && !empty, |container| {
                let rows = std::rc::Rc::new(rows);
                container.child(
                    uniform_list(
                        "values",
                        row_count,
                        cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
                            range
                                .map(|index| this.inspection_row(rows[index].clone(), index, cx))
                                .collect()
                        }),
                    )
                    .track_scroll(self.inspection_scroll.clone())
                    .flex_1()
                    .min_h_0()
                    .w_full(),
                )
            })
            .when(native || empty, |container| {
                container.child(
                    div()
                        .id("values-empty")
                        .w_full()
                        .min_w_0()
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scroll()
                        .when(native, |s| {
                            s.child(
                                div()
                                    .p_4()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .child(
                                        self.icon("terminal")
                                            .size(px(16.))
                                            .text_color(self.theme.color("muted")),
                                    )
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .text_xs()
                                            .text_color(self.theme.color("muted"))
                                            .child("CPU registers are shown in Native Assembly"),
                                    )
                                    .child(self.control("bug", "Java", "java-launch", cx)),
                            )
                        })
                        .when(!native && empty, |s| {
                            s.child(
                                div()
                                    .p_6()
                                    .flex()
                                    .flex_col()
                                    .items_center()
                                    .gap_2()
                                    .text_color(self.theme.color("muted"))
                                    .child(
                                        self.icon("eye")
                                            .size(px(22.))
                                            .text_color(self.theme.color("muted")),
                                    )
                                    .child(div().text_xs().child(if self.inspection.loading {
                                        "Loading…"
                                    } else if self.session.is_none() {
                                        "Start Java debugging to inspect values"
                                    } else if self.current_line.is_none() {
                                        "Pause Java execution to inspect values"
                                    } else if self.inspector_tab == "Watch" {
                                        "Add a watch expression below"
                                    } else {
                                        "No variables in this frame"
                                    }))
                                    .when(self.session.is_none(), |s| {
                                        s.child(self.control(
                                            "play",
                                            "Launch Java",
                                            "java-launch",
                                            cx,
                                        ))
                                    }),
                            )
                        }),
                )
            })
            .when_some(error, |s, error| {
                s.child(
                    div()
                        .p_2()
                        .border_t_1()
                        .border_color(self.theme.color("subtle_border"))
                        .text_xs()
                        .whitespace_normal()
                        .text_color(self.theme.color("red"))
                        .child(error),
                )
            })
            .when(self.inspector_tab == "Watch" && !native, |s| {
                s.child(
                    div()
                        .p_2()
                        .flex()
                        .items_center()
                        .gap_1()
                        .border_t_1()
                        .border_color(self.theme.color("subtle_border"))
                        .child(div().flex_1().min_w_0().child(self.fields[4].clone()))
                        .child(self.control("plus", "", "watch", cx)),
                )
            })
    }
}

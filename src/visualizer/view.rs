use super::{DiffKind, VizBuckets, VizGraph, VizResponse, VizSequence, VizTable, layout};
use crate::{inspection::transport::Request, *};

impl Debugger {
    pub(crate) fn pin_and_visualize(&mut self, id: String, label: String) {
        self.visualizer.pin(id.clone(), label);
        self.layout.activate(dock::Tab::Visualizer);
        if let Some(pane) = self.layout.root.pane_for(dock::Tab::Visualizer) {
            self.focused_dock = pane;
        }
        self.persist_layout();
        self.request_visualize_for(&id);
    }

    pub(crate) fn request_visualize_active(&mut self) {
        if let Some(target) = self.visualizer.active_target() {
            let id = target.id.clone();
            self.request_visualize_for(&id);
        }
    }

    /// Quietly refresh the next stale inactive pinned tab (up to 6 tabs) after the active tab lands.
    /// Chained one-by-one so stepping immediately cancels remaining refreshes via epoch filtering.
    pub(crate) fn request_visualize_inactive_next(&mut self) {
        if !self.layout.root.is_visible(dock::Tab::Visualizer)
            || self.session.is_none()
            || self.current_line.is_none()
            || self.step_started.is_some()
            || self.inspection.stale
        {
            return;
        }
        let epoch = self.inspection.epoch;
        let active_idx = self.visualizer.active;
        let next_id = self
            .visualizer
            .targets
            .iter()
            .enumerate()
            .take(6)
            .find(|(idx, t)| {
                *idx != active_idx
                    && !self.visualizer.loading.contains(&t.id)
                    && self
                        .visualizer
                        .snapshots
                        .get(&t.id)
                        .is_none_or(|snap| snap.epoch != epoch)
            })
            .map(|(_, t)| t.id.clone());
        if let Some(id) = next_id {
            self.request_visualize_for(&id);
        }
    }

    pub(crate) fn request_visualize_for(&mut self, id: &str) {
        if self.session.is_none()
            || self.current_line.is_none()
            || self.step_started.is_some()
            || self.inspection.stale
        {
            return;
        }
        let Some(target) = self.visualizer.targets.iter().find(|t| t.id == id) else {
            return;
        };
        let mode = target.mode.clone();
        let max_nodes = target.max_nodes;
        let epoch = self.inspection.epoch;
        self.visualizer.on_new_epoch(epoch);
        self.visualizer.loading.insert(id.to_owned());
        self.session.as_ref().unwrap().inspect_values(Request {
            epoch,
            thread: self.java_thread.clone(),
            frame: self.selected_frame.saturating_sub(1),
            id: id.to_owned(),
            start: max_nodes,
            watches: Some(vec![mode]),
            visualize: true,
        });
    }

    pub(crate) fn visualizer_pane(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let native =
            self.native.session.is_some() || !self.native.code.is_empty() || self.native.finished;
        let active_target = self.visualizer.active_target().cloned();
        let snapshot = active_target
            .as_ref()
            .and_then(|t| self.visualizer.snapshots.get(&t.id))
            .cloned();
        let is_loading = active_target
            .as_ref()
            .is_some_and(|t| self.visualizer.loading.contains(&t.id));

        div()
            .id("visualizer-pane")
            .flex_1()
            .min_w_0()
            .min_h_0()
            .flex()
            .flex_col()
            .bg(self.theme.color("background"))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|s, _, _, cx| {
                    s.focused_pane = "visualizer";
                    cx.notify();
                }),
            )
            // Top target tabs + mode switcher bar
            .child(self.visualizer_toolbar(active_target.as_ref(), snapshot.as_ref(), cx))
            // Main body
            .child(if native {
                self.visualizer_empty_state(
                    "Object Visualizer is available for Java debugging sessions",
                    false,
                    cx,
                )
                .into_any_element()
            } else if active_target.is_none() {
                self.visualizer_quick_pick(cx).into_any_element()
            } else if let Some(resp) = snapshot {
                if let Some(error) = &resp.error {
                    self.visualizer_error_state(&resp.root_name, error, cx)
                        .into_any_element()
                } else {
                    let target = active_target.unwrap();
                    match resp.active_view.as_str() {
                        "sequence" => {
                            if let Some(seq) = &resp.sequence {
                                self.render_sequence(&target, &resp, seq, cx)
                                    .into_any_element()
                            } else {
                                self.visualizer_empty_state("No sequence data", false, cx)
                                    .into_any_element()
                            }
                        }
                        "table" => {
                            if let Some(table) = &resp.table {
                                self.render_table(&target, &resp, table, cx)
                                    .into_any_element()
                            } else {
                                self.visualizer_empty_state("No table data", false, cx)
                                    .into_any_element()
                            }
                        }
                        "buckets" => {
                            if let Some(buckets) = &resp.buckets {
                                self.render_buckets(&resp, buckets, cx).into_any_element()
                            } else {
                                self.visualizer_empty_state("No hash bucket data", false, cx)
                                    .into_any_element()
                            }
                        }
                        "tree" | "linked" | "graph" => {
                            if let Some(graph) = &resp.graph {
                                self.render_graph(&target, &resp, graph, cx)
                                    .into_any_element()
                            } else {
                                self.visualizer_empty_state("No graph data", false, cx)
                                    .into_any_element()
                            }
                        }
                        _ => self
                            .visualizer_empty_state("Unsupported object shape", false, cx)
                            .into_any_element(),
                    }
                }
            } else if is_loading {
                self.visualizer_empty_state("Loading visualization…", false, cx)
                    .into_any_element()
            } else if self.session.is_none() {
                self.visualizer_empty_state("Start Java debugging to visualize objects", true, cx)
                    .into_any_element()
            } else if self.current_line.is_none() {
                self.visualizer_empty_state("Pause execution to update visualization", false, cx)
                    .into_any_element()
            } else {
                self.visualizer_empty_state("Click Refresh or step to inspect object", false, cx)
                    .into_any_element()
            })
    }

    fn visualizer_toolbar(
        &self,
        active: Option<&super::PinnedTarget>,
        snapshot: Option<&VizResponse>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let is_graph = snapshot
            .is_some_and(|r| matches!(r.active_view.as_str(), "tree" | "linked" | "graph"));
        let available_views = snapshot
            .map(|r| r.available_views.clone())
            .unwrap_or_default();
        let active_view = snapshot
            .map(|r| r.active_view.clone())
            .unwrap_or_default();
        let zoom_pct = active
            .map(|t| (t.camera.zoom * 100.0).round() as i32)
            .unwrap_or(100);

        div()
            .min_h(px(30.))
            .px_2()
            .py_1()
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_between()
            .gap_2()
            .border_b_1()
            .border_color(self.theme.color("subtle_border"))
            .bg(self.theme.color("dark_background"))
            // Left: pinned target pills
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap_1()
                    .overflow_hidden()
                    .when(self.visualizer.targets.is_empty(), |row| {
                        row.child(
                            div()
                                .text_xs()
                                .text_color(self.theme.color("muted"))
                                .child("Object Visualizer — pin from Locals / Watch or pick below"),
                        )
                    })
                    .children(
                        self.visualizer
                            .targets
                            .iter()
                            .enumerate()
                            .map(|(idx, target)| {
                                let selected = idx == self.visualizer.active;
                                let target_id = target.id.clone();
                                div()
                                    .id(("viz-target-pill", idx))
                                    .h(px(22.))
                                    .px_2()
                                    .rounded(px(4.))
                                    .border_1()
                                    .border_color(self.theme.color(if selected {
                                        "accent"
                                    } else {
                                        "subtle_border"
                                    }))
                                    .bg(self.theme.color(if selected {
                                        "selection"
                                    } else {
                                        "background"
                                    }))
                                    .flex()
                                    .items_center()
                                    .gap_1()
                                    .text_xs()
                                    .text_color(self.theme.color(if selected {
                                        "foreground"
                                    } else {
                                        "muted"
                                    }))
                                    .cursor_pointer()
                                    .child(target.label.clone())
                                    .child(
                                        div()
                                            .id(("viz-unpin", idx))
                                            .px(px(2.))
                                            .rounded(px(3.))
                                            .hover(|s| {
                                                s.bg(self.theme.color("lighter_background"))
                                            })
                                            .child(self.icon("close").size(px(10.)))
                                            .on_click(cx.listener(move |s, _, _, cx| {
                                                s.visualizer.unpin(idx);
                                                cx.stop_propagation();
                                                cx.notify();
                                            })),
                                    )
                                    .on_click(cx.listener(move |s, _, _, cx| {
                                        s.visualizer.active = idx;
                                        let epoch = s.inspection.epoch;
                                        let stale = s
                                            .visualizer
                                            .snapshots
                                            .get(&target_id)
                                            .is_none_or(|snap| snap.epoch != epoch);
                                        if stale && !s.visualizer.loading.contains(&target_id) {
                                            s.request_visualize_for(&target_id);
                                        }
                                        cx.notify();
                                    }))
                            }),
                    ),
            )
            // Right: mode switcher + camera controls
            .child(
                div()
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .gap_1()
                    .when(available_views.len() > 1, |bar| {
                        bar.children(available_views.into_iter().enumerate().map(|(i, mode)| {
                            let is_current = mode == active_view;
                            let label = match mode.as_str() {
                                "sequence" => "Array",
                                "table" => "Table",
                                "buckets" => "Buckets",
                                "tree" => "Tree",
                                "linked" => "List",
                                "graph" => "Graph",
                                _ => "View",
                            };
                            let mode_clone = mode.clone();
                            div()
                                .id(("viz-mode", i))
                                .h(px(22.))
                                .px_2()
                                .rounded(px(4.))
                                .border_1()
                                .border_color(self.theme.color(if is_current {
                                    "accent"
                                } else {
                                    "subtle_border"
                                }))
                                .bg(self.theme.color(if is_current {
                                    "selection"
                                } else {
                                    "background"
                                }))
                                .flex()
                                .items_center()
                                .text_xs()
                                .text_color(self.theme.color(if is_current {
                                    "foreground"
                                } else {
                                    "muted"
                                }))
                                .cursor_pointer()
                                .child(label)
                                .on_click(cx.listener(move |s, _, _, cx| {
                                    if let Some(t) = s.visualizer.active_target_mut() {
                                        t.mode = mode_clone.clone();
                                        t.camera.auto_fitted = false;
                                    }
                                    s.request_visualize_active();
                                    cx.notify();
                                }))
                        }))
                    })
                    .when(is_graph, |bar| {
                        let show_fields = active.is_some_and(|t| t.show_fields);
                        bar.child(
                            div()
                                .w(px(1.))
                                .h(px(14.))
                                .mx_1()
                                .bg(self.theme.color("subtle_border")),
                        )
                        .child(
                            div()
                                .id("viz-toggle-fields")
                                .h(px(22.))
                                .px_2()
                                .rounded(px(4.))
                                .border_1()
                                .border_color(self.theme.color(if show_fields {
                                    "accent"
                                } else {
                                    "subtle_border"
                                }))
                                .bg(self.theme.color(if show_fields {
                                    "selection"
                                } else {
                                    "background"
                                }))
                                .hover(|s| s.bg(self.theme.color("lighter_background")))
                                .flex()
                                .items_center()
                                .text_xs()
                                .text_color(self.theme.color(if show_fields {
                                    "foreground"
                                } else {
                                    "muted"
                                }))
                                .cursor_pointer()
                                .child("Fields")
                                .on_click(cx.listener(|s, _, _, cx| {
                                    let vp = s.visualizer.canvas_viewport;
                                    if let Some(t) = s.visualizer.active_target_mut() {
                                        t.show_fields = !t.show_fields;
                                    }
                                    if let Some(t) = s.visualizer.active_target().cloned() {
                                        if let Some(graph) = s
                                            .visualizer
                                            .snapshots
                                            .get(&t.id)
                                            .and_then(|r| r.graph.as_ref())
                                        {
                                            let (nw, nh) = if t.show_fields {
                                                (layout::NODE_W_EXPANDED, layout::NODE_H_EXPANDED)
                                            } else {
                                                (layout::NODE_W, layout::NODE_H)
                                            };
                                            let l = layout::compute_layout_sized(graph, nw, nh);
                                            if let Some(tm) = s.visualizer.active_target_mut() {
                                                tm.camera.fit_bounds(
                                                    vp.0.max(520.0),
                                                    vp.1.max(320.0),
                                                    l.bounds,
                                                );
                                            }
                                        }
                                    }
                                    cx.notify();
                                })),
                        )
                        .child(self.viz_small_btn("viz-zoom-out", "-", cx, |s| {
                            if let Some(t) = s.visualizer.active_target_mut() {
                                t.camera.zoom_by(0.85);
                            }
                        }))
                        .child(
                            div()
                                .text_xs()
                                .px_1()
                                .text_color(self.theme.color("muted"))
                                .child(format!("{zoom_pct}%")),
                        )
                        .child(self.viz_small_btn("viz-zoom-in", "+", cx, |s| {
                            if let Some(t) = s.visualizer.active_target_mut() {
                                t.camera.zoom_by(1.18);
                            }
                        }))
                        .child(self.viz_small_btn("viz-fit", "Fit", cx, |s| {
                            let vp = s.visualizer.canvas_viewport;
                            if let Some(t) = s.visualizer.active_target().cloned() {
                                if let Some(graph) = s
                                    .visualizer
                                    .snapshots
                                    .get(&t.id)
                                    .and_then(|r| r.graph.as_ref())
                                {
                                    let (nw, nh) = if t.show_fields {
                                        (layout::NODE_W_EXPANDED, layout::NODE_H_EXPANDED)
                                    } else {
                                        (layout::NODE_W, layout::NODE_H)
                                    };
                                    let l = layout::compute_layout_sized(graph, nw, nh);
                                    if let Some(tm) = s.visualizer.active_target_mut() {
                                        tm.camera.fit_bounds(
                                            vp.0.max(520.0),
                                            vp.1.max(320.0),
                                            l.bounds,
                                        );
                                    }
                                }
                            }
                        }))
                    })
                    .when(active.is_some(), |bar| {
                        bar.child(self.viz_small_btn("viz-refresh", "↻", cx, |s| {
                            s.request_visualize_active();
                        }))
                    }),
            )
    }

    fn viz_small_btn(
        &self,
        id: &'static str,
        label: &'static str,
        cx: &mut Context<Self>,
        action: impl Fn(&mut Self) + 'static,
    ) -> impl IntoElement {
        div()
            .id(id)
            .h(px(22.))
            .px_2()
            .rounded(px(4.))
            .border_1()
            .border_color(self.theme.color("subtle_border"))
            .bg(self.theme.color("background"))
            .hover(|s| s.bg(self.theme.color("lighter_background")))
            .flex()
            .items_center()
            .justify_center()
            .text_xs()
            .text_color(self.theme.color("foreground"))
            .cursor_pointer()
            .child(label)
            .on_click(cx.listener(move |s, _, _, cx| {
                action(s);
                cx.notify();
            }))
    }

    fn visualizer_quick_pick(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let candidates: Vec<(String, String, String, String)> = self
            .inspection
            .locals
            .iter()
            .chain(&self.inspection.watches)
            .filter(|n| n.expandable && n.kind != "fields")
            .map(|n| {
                let simple_type = n
                    .type_name
                    .rsplit('.')
                    .next()
                    .unwrap_or(&n.type_name)
                    .replace('$', ".");
                (n.id.clone(), n.name.clone(), simple_type, n.summary.clone())
            })
            .collect();

        div()
            .id("viz-quick-pick")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .p_5()
            .flex()
            .flex_col()
            .items_center()
            .gap_3()
            .child(
                self.icon("object")
                    .size(px(24.))
                    .text_color(self.theme.color("accent")),
            )
            .child(
                div()
                    .text_sm()
                    .text_color(self.theme.color("foreground"))
                    .child("Visualize Live Data Structures"),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(self.theme.color("muted"))
                    .child(if candidates.is_empty() {
                        "Pause on a Java frame with arrays, maps, trees, or linked objects"
                    } else {
                        "Pick an object from the current frame (or click the eye icon in Locals / Watch):"
                    }),
            )
            .when(!candidates.is_empty(), |box_el| {
                box_el.child(
                    div()
                        .w_full()
                        .max_w(px(560.))
                        .flex()
                        .flex_wrap()
                        .justify_center()
                        .gap_2()
                        .children(candidates.into_iter().enumerate().map(
                            |(i, (id, name, ty, summary))| {
                                let id_clone = id.clone();
                                let name_clone = name.clone();
                                div()
                                    .id(("viz-candidate", i))
                                    .px_3()
                                    .py_2()
                                    .rounded(px(6.))
                                    .border_1()
                                    .border_color(self.theme.color("border"))
                                    .bg(self.theme.color("dark_background"))
                                    .hover(|s| {
                                        s.bg(self.theme.color("lighter_background"))
                                            .border_color(self.theme.color("accent"))
                                    })
                                    .cursor_pointer()
                                    .flex()
                                    .flex_col()
                                    .gap(px(2.))
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap_2()
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .text_color(self.theme.color("foreground"))
                                                    .child(name),
                                            )
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .text_color(self.theme.color("blue"))
                                                    .child(ty),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(self.theme.color("muted"))
                                            .child(summary),
                                    )
                                    .on_click(cx.listener(move |s, _, _, cx| {
                                        s.pin_and_visualize(id_clone.clone(), name_clone.clone());
                                        cx.notify();
                                    }))
                            },
                        )),
                )
            })
            .when(self.session.is_none(), |s| {
                s.child(self.control("play", "Launch Java", "java-launch", cx))
            })
    }

    fn visualizer_empty_state(
        &self,
        message: &str,
        show_launch: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        div()
            .flex_1()
            .min_h_0()
            .p_6()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap_2()
            .text_color(self.theme.color("muted"))
            .child(self.icon("object").size(px(22.)).text_color(self.theme.color("muted")))
            .child(div().text_xs().child(message.to_owned()))
            .when(show_launch, |s| {
                s.child(self.control("play", "Launch Java", "java-launch", cx))
            })
    }

    fn visualizer_error_state(
        &self,
        name: &str,
        error: &str,
        _cx: &mut Context<Self>,
    ) -> impl IntoElement {
        div()
            .flex_1()
            .min_h_0()
            .p_6()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap_2()
            .child(
                div()
                    .text_xs()
                    .text_color(self.theme.color("foreground"))
                    .child(name.to_owned()),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(self.theme.color("red"))
                    .child(error.to_owned()),
            )
    }

    fn render_sequence(
        &self,
        target: &super::PinnedTarget,
        resp: &VizResponse,
        seq: &VizSequence,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let simple_type = resp
            .root_type
            .rsplit('.')
            .next()
            .unwrap_or(&resp.root_type)
            .replace('$', ".");
        let badge_colors = ["accent", "green", "blue", "magenta", "orange", "red"];
        // Map index -> list of (var_name, color_role)
        let mut markers: BTreeMap<usize, Vec<(String, &'static str)>> = BTreeMap::new();
        for (ci, fi) in resp.frame_ints.iter().enumerate() {
            let pinned = target.pinned_indices.contains(&fi.name)
                || (target.pinned_indices.is_empty()
                    && fi.value >= 0
                    && (fi.value as usize) < seq.total
                    && matches!(
                        fi.name.as_str(),
                        "i" | "j" | "k" | "lo" | "low" | "hi" | "high" | "mid" | "left" | "right" | "idx" | "index" | "pos" | "cur" | "head" | "tail"
                    ));
            if pinned && fi.value >= 0 {
                markers
                    .entry(fi.value as usize)
                    .or_default()
                    .push((fi.name.clone(), badge_colors[ci % badge_colors.len()]));
            }
        }

        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            // Info + Index Pin Bar
            .child(
                div()
                    .px_3()
                    .py_2()
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .border_b_1()
                    .border_color(self.theme.color("subtle_border"))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .text_xs()
                            .child(
                                div()
                                    .text_color(self.theme.color("foreground"))
                                    .child(resp.root_name.clone()),
                            )
                            .child(
                                div()
                                    .text_color(self.theme.color("blue"))
                                    .child(simple_type),
                            )
                            .child(
                                div()
                                    .text_color(self.theme.color("muted"))
                                    .child(if seq.truncated {
                                        format!("showing {} / {} items", seq.items.len(), seq.total)
                                    } else {
                                        format!("{} items", seq.total)
                                    }),
                            ),
                    )
                    .when(!resp.frame_ints.is_empty(), |bar| {
                        bar.child(
                            div()
                                .flex()
                                .items_center()
                                .gap_1()
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(self.theme.color("muted"))
                                        .child("Indices:"),
                                )
                                .children(resp.frame_ints.iter().enumerate().map(|(ci, fi)| {
                                    let active = target.pinned_indices.contains(&fi.name)
                                        || (target.pinned_indices.is_empty()
                                            && fi.value >= 0
                                            && (fi.value as usize) < seq.total
                                            && matches!(
                                                fi.name.as_str(),
                                                "i" | "j" | "k" | "lo" | "low" | "hi" | "high" | "mid" | "left" | "right" | "idx" | "index" | "pos" | "cur" | "head" | "tail"
                                            ));
                                    let role = badge_colors[ci % badge_colors.len()];
                                    let name = fi.name.clone();
                                    div()
                                        .id(("viz-idx-pin", ci))
                                        .px_2()
                                        .py(px(1.))
                                        .rounded(px(4.))
                                        .border_1()
                                        .border_color(self.theme.color(if active {
                                            role
                                        } else {
                                            "subtle_border"
                                        }))
                                        .bg(if active {
                                            blend(
                                                self.theme.color("background"),
                                                self.theme.color(role),
                                                0.18,
                                            )
                                        } else {
                                            self.theme.color("dark_background")
                                        })
                                        .text_xs()
                                        .text_color(self.theme.color(if active {
                                            role
                                        } else {
                                            "muted"
                                        }))
                                        .cursor_pointer()
                                        .child(format!("{}={}", fi.name, fi.value))
                                        .on_click(cx.listener(move |s, _, _, cx| {
                                            if let Some(t) = s.visualizer.active_target_mut() {
                                                if !t.pinned_indices.remove(&name) {
                                                    t.pinned_indices.insert(name.clone());
                                                }
                                            }
                                            cx.notify();
                                        }))
                                })),
                        )
                    }),
            )
            // Cells grid
            .child(
                div()
                    .id("viz-seq-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .p_4()
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap_2()
                            .children(seq.items.iter().map(|item| {
                                let diff = self.visualizer.seq_diff(
                                    &target.id,
                                    item.index,
                                    &item.value,
                                );
                                let border_role = match diff {
                                    DiffKind::Added => "green",
                                    DiffKind::Modified => "orange",
                                    DiffKind::Unchanged => "border",
                                };
                                let val_role = match item.kind.as_str() {
                                    "string" => "green",
                                    "number" | "boolean" => "orange",
                                    "null" => "muted",
                                    _ => "foreground",
                                };
                                let cell_markers = markers.get(&item.index).cloned().unwrap_or_default();
                                let oid = item.object_id;
                                let cell_label = format!("{}[{}]", resp.root_name, item.index);

                                div()
                                    .id(("viz-seq-cell", item.index))
                                    .flex()
                                    .flex_col()
                                    .items_center()
                                    .gap(px(3.))
                                    // Optional index pointer badges
                                    .child(
                                        div()
                                            .h(px(18.))
                                            .flex()
                                            .items_center()
                                            .gap(px(3.))
                                            .children(cell_markers.into_iter().map(
                                                |(mname, role)| {
                                                    div()
                                                        .px(px(5.))
                                                        .py(px(1.))
                                                        .rounded(px(3.))
                                                        .bg(blend(
                                                            self.theme.color("background"),
                                                            self.theme.color(role),
                                                            0.25,
                                                        ))
                                                        .border_1()
                                                        .border_color(self.theme.color(role))
                                                        .text_xs()
                                                        .text_color(self.theme.color(role))
                                                        .child(format!("{mname} ↓"))
                                                },
                                            )),
                                    )
                                    // Cell card
                                    .child(
                                        div()
                                            .id(("viz-seq-card", item.index))
                                            .min_w(px(64.))
                                            .max_w(px(180.))
                                            .px_2()
                                            .py(px(6.))
                                            .rounded(px(5.))
                                            .border_1()
                                            .border_color(self.theme.color(border_role))
                                            .bg(match diff {
                                                DiffKind::Added => blend(
                                                    self.theme.color("dark_background"),
                                                    self.theme.color("green"),
                                                    0.15,
                                                ),
                                                DiffKind::Modified => blend(
                                                    self.theme.color("dark_background"),
                                                    self.theme.color("orange"),
                                                    0.18,
                                                ),
                                                DiffKind::Unchanged => {
                                                    self.theme.color("dark_background")
                                                }
                                            })
                                            .when(oid.is_some(), |el| {
                                                el.cursor_pointer().hover(|s| {
                                                    s.border_color(self.theme.color("accent"))
                                                })
                                            })
                                            .flex()
                                            .flex_col()
                                            .items_center()
                                            .gap(px(2.))
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .text_color(self.theme.color("muted"))
                                                    .child(format!("[{}]", item.index)),
                                            )
                                            .child(
                                                div()
                                                    .max_w(px(164.))
                                                    .truncate()
                                                    .text_sm()
                                                    .text_color(self.theme.color(val_role))
                                                    .child(item.value.clone()),
                                            )
                                            .when_some(oid, |el, obj_id| {
                                                el.on_click(cx.listener(move |s, _, _, cx| {
                                                    s.pin_and_visualize(
                                                        format!("obj:{obj_id}"),
                                                        cell_label.clone(),
                                                    );
                                                    cx.notify();
                                                }))
                                            }),
                                    )
                            })),
                    ),
            )
    }

    fn render_table(
        &self,
        target: &super::PinnedTarget,
        resp: &VizResponse,
        table: &VizTable,
        _cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let simple_type = resp
            .root_type
            .rsplit('.')
            .next()
            .unwrap_or(&resp.root_type)
            .replace('$', ".");
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .child(
                div()
                    .px_3()
                    .py_2()
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .gap_2()
                    .border_b_1()
                    .border_color(self.theme.color("subtle_border"))
                    .text_xs()
                    .child(
                        div()
                            .text_color(self.theme.color("foreground"))
                            .child(resp.root_name.clone()),
                    )
                    .child(
                        div()
                            .text_color(self.theme.color("blue"))
                            .child(simple_type),
                    )
                    .child(
                        div()
                            .text_color(self.theme.color("muted"))
                            .child(if table.truncated {
                                format!("showing {} / {} entries", table.entries.len(), table.total)
                            } else {
                                format!("{} entries", table.total)
                            }),
                    ),
            )
            // Table header
            .child(
                div()
                    .h(px(24.))
                    .px_3()
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .border_b_1()
                    .border_color(self.theme.color("subtle_border"))
                    .bg(self.theme.color("dark_background"))
                    .text_xs()
                    .text_color(self.theme.color("muted"))
                    .child(div().w(px(36.)).child("#"))
                    .child(div().w(relative(0.38)).child("Key"))
                    .child(div().w(relative(0.42)).child("Value"))
                    .child(div().flex_1().child("Types")),
            )
            .child(
                div()
                    .id("viz-table-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .when(table.entries.is_empty(), |s| {
                        s.child(
                            div()
                                .p_4()
                                .text_xs()
                                .text_color(self.theme.color("muted"))
                                .child("Map is empty"),
                        )
                    })
                    .children(table.entries.iter().map(|entry| {
                        let diff = self
                            .visualizer
                            .table_diff(&target.id, &entry.key, &entry.value);
                        let bg = match diff {
                            DiffKind::Added => blend(
                                self.theme.color("background"),
                                self.theme.color("green"),
                                0.14,
                            ),
                            DiffKind::Modified => blend(
                                self.theme.color("background"),
                                self.theme.color("orange"),
                                0.16,
                            ),
                            DiffKind::Unchanged => self.theme.color(if entry.index % 2 == 0 {
                                "background"
                            } else {
                                "dark_background"
                            }),
                        };
                        div()
                            .h(px(28.))
                            .px_3()
                            .flex()
                            .items_center()
                            .bg(bg)
                            .text_xs()
                            .child(
                                div()
                                    .w(px(36.))
                                    .text_color(self.theme.color("muted"))
                                    .child(entry.index.to_string()),
                            )
                            .child(
                                div()
                                    .w(relative(0.38))
                                    .pr_2()
                                    .truncate()
                                    .text_color(self.theme.color("green"))
                                    .child(entry.key.clone()),
                            )
                            .child(
                                div()
                                    .w(relative(0.42))
                                    .pr_2()
                                    .truncate()
                                    .text_color(self.theme.color(match diff {
                                        DiffKind::Added => "green",
                                        DiffKind::Modified => "orange",
                                        DiffKind::Unchanged => "foreground",
                                    }))
                                    .child(entry.value.clone()),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .truncate()
                                    .text_color(self.theme.color("muted"))
                                    .child(format!("{} → {}", entry.key_type, entry.value_type)),
                            )
                    })),
            )
    }

    fn render_buckets(
        &self,
        resp: &VizResponse,
        buckets: &VizBuckets,
        _cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let load = if buckets.capacity > 0 {
            buckets.size as f32 / buckets.capacity as f32
        } else {
            0.0
        };
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .child(
                div()
                    .px_3()
                    .py_2()
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .flex_wrap()
                    .gap_3()
                    .border_b_1()
                    .border_color(self.theme.color("subtle_border"))
                    .text_xs()
                    .child(
                        div()
                            .text_color(self.theme.color("foreground"))
                            .child(resp.root_name.clone()),
                    )
                    .child(
                        div()
                            .text_color(self.theme.color("blue"))
                            .child(format!("capacity {}", buckets.capacity)),
                    )
                    .child(
                        div()
                            .text_color(self.theme.color("muted"))
                            .child(format!(
                                "{} entries, {}/{} buckets used, load {:.2}, max chain {}",
                                buckets.size,
                                buckets.non_empty,
                                buckets.capacity,
                                load,
                                buckets.max_chain
                            )),
                    )
                    .when(buckets.treeified > 0, |bar| {
                        bar.child(
                            div()
                                .px_2()
                                .rounded(px(3.))
                                .bg(blend(
                                    self.theme.color("background"),
                                    self.theme.color("orange"),
                                    0.2,
                                ))
                                .text_color(self.theme.color("orange"))
                                .child(format!("{} treeified", buckets.treeified)),
                        )
                    }),
            )
            .child(
                div()
                    .id("viz-buckets-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .p_3()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .when(buckets.buckets.is_empty(), |s| {
                        s.child(
                            div()
                                .text_xs()
                                .text_color(self.theme.color("muted"))
                                .child("No occupied buckets"),
                        )
                    })
                    .children(buckets.buckets.iter().map(|bucket| {
                        let collision = bucket.entries.len() > 1;
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            // Bucket slot badge
                            .child(
                                div()
                                    .w(px(64.))
                                    .flex_shrink_0()
                                    .px_2()
                                    .py_1()
                                    .rounded(px(4.))
                                    .border_1()
                                    .border_color(self.theme.color(if bucket.treeified {
                                        "orange"
                                    } else if collision {
                                        "accent"
                                    } else {
                                        "border"
                                    }))
                                    .bg(self.theme.color("dark_background"))
                                    .text_xs()
                                    .text_color(self.theme.color("muted"))
                                    .child(format!("[{}]", bucket.index)),
                            )
                            // Chain of entries
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .flex_wrap()
                                    .items_center()
                                    .gap_1()
                                    .children(bucket.entries.iter().enumerate().map(
                                        |(ei, entry)| {
                                            div()
                                                .flex()
                                                .items_center()
                                                .gap_1()
                                                .when(ei > 0, |row| {
                                                    row.child(
                                                        div()
                                                            .text_xs()
                                                            .text_color(self.theme.color("accent"))
                                                            .child("→"),
                                                    )
                                                })
                                                .child(
                                                    div()
                                                        .px_2()
                                                        .py_1()
                                                        .rounded(px(4.))
                                                        .border_1()
                                                        .border_color(self.theme.color("border"))
                                                        .bg(self.theme.color("dark_background"))
                                                        .text_xs()
                                                        .flex()
                                                        .items_center()
                                                        .gap_1()
                                                        .child(
                                                            div()
                                                                .text_color(
                                                                    self.theme.color("green"),
                                                                )
                                                                .child(entry.key.clone()),
                                                        )
                                                        .child(
                                                            div()
                                                                .text_color(
                                                                    self.theme.color("muted"),
                                                                )
                                                                .child("="),
                                                        )
                                                        .child(
                                                            div()
                                                                .text_color(
                                                                    self.theme.color("foreground"),
                                                                )
                                                                .child(entry.value.clone()),
                                                        ),
                                                )
                                        },
                                    )),
                            )
                    })),
            )
    }

    fn render_graph(
        &self,
        target: &super::PinnedTarget,
        resp: &VizResponse,
        graph: &VizGraph,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let (node_w, node_h) = if target.show_fields {
            (layout::NODE_W_EXPANDED, layout::NODE_H_EXPANDED)
        } else {
            (layout::NODE_W, layout::NODE_H)
        };
        let graph_layout = self
            .visualizer
            .cached_layout(&target.id, target.show_fields)
            .unwrap_or_else(|| Arc::new(layout::compute_layout_sized(graph, node_w, node_h)));
        let camera = target.camera;
        let selected_id = target.selected_node;
        let selected_node = selected_id.and_then(|sid| {
            graph
                .nodes
                .iter()
                .find(|n| n.object_id == sid)
                .cloned()
        });
        let show_fields = target.show_fields;
        let canvas_node_ids: BTreeSet<u64> = if selected_node.is_some() {
            graph.nodes.iter().map(|n| n.object_id).collect()
        } else {
            BTreeSet::new()
        };
        let vp_w = if self.visualizer.canvas_viewport.0 > 1.0 {
            self.visualizer.canvas_viewport.0
        } else {
            520.0
        };
        let vp_h = if self.visualizer.canvas_viewport.1 > 1.0 {
            self.visualizer.canvas_viewport.1
        } else {
            320.0
        };
        let prev_vp = self.visualizer.canvas_viewport;
        let target_id = target.id.clone();

        // Colors for the painted canvas layer (RAD-Debugger grid + edges + arrowheads)
        let grid_color = blend(
            self.theme.color("background"),
            self.theme.color("subtle_border"),
            0.45,
        );
        let edge_color = self.theme.color("muted");
        let back_edge_color = self.theme.color("red");
        let left_color = self.theme.color("blue");
        let right_color = self.theme.color("magenta");

        let edges_for_paint = graph.edges.clone();
        let layout_for_paint = graph_layout.clone();
        let is_linked = graph.layout == "linked";
        let view_entity = cx.entity().downgrade();

        // Precompute visible screen-space edge midpoint labels (culled to viewport, hidden at low zoom)
        let edge_labels: Vec<(f32, f32, String, &'static str)> = if camera.zoom < 0.45 {
            Vec::new()
        } else {
            graph
                .edges
                .iter()
                .filter_map(|e| {
                    if e.label.is_empty() && !e.back_edge {
                        return None;
                    }
                    let from = graph_layout.nodes.get(&e.from)?;
                    let to = graph_layout.nodes.get(&e.to)?;
                    let (x1, y1, x2, y2) = if is_linked && !e.back_edge {
                        (from.right_x(), from.center_y(), to.x, to.center_y())
                    } else {
                        (from.center_x(), from.bottom_y(), to.center_x(), to.y)
                    };
                    let mx = (x1 + x2) * 0.5;
                    let my = if e.back_edge {
                        from.y.min(to.y) - 34.0
                    } else {
                        (y1 + y2) * 0.5
                    };
                    let (sx, sy) = camera.screen_from_canvas(vp_w, vp_h, mx, my);
                    if sx < -48.0 || sx > vp_w + 48.0 || sy < -32.0 || sy > vp_h + 32.0 {
                        return None;
                    }
                    let text = if e.back_edge {
                        format!("↩ {}", if e.label.is_empty() { "cycle" } else { &e.label })
                    } else {
                        e.label.clone()
                    };
                    let role = if e.back_edge {
                        "red"
                    } else if e.slot == "left" {
                        "blue"
                    } else if e.slot == "right" {
                        "magenta"
                    } else {
                        "muted"
                    };
                    Some((sx, sy, text, role))
                })
                .collect()
        };

        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            // Stats strip
            .child(
                div()
                    .px_3()
                    .py(px(4.))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_between()
                    .border_b_1()
                    .border_color(self.theme.color("subtle_border"))
                    .text_xs()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .text_color(self.theme.color("foreground"))
                                    .child(resp.root_name.clone()),
                            )
                            .child(
                                div()
                                    .text_color(self.theme.color("muted"))
                                    .child(format!(
                                        "{} nodes, {} edges{}",
                                        graph.nodes.len(),
                                        graph.edges.len(),
                                        if graph.truncated { " (truncated)" } else { "" }
                                    )),
                            ),
                    )
                    .child(
                        div()
                            .text_color(self.theme.color("muted"))
                            .child("Drag to pan, Scroll to zoom, Click node to inspect"),
                    ),
            )
            // Main horizontal split: 2D Canvas + Collapsible Right-Hand Node Inspector Drawer
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .min_w_0()
                    .flex()
                    .child(
                        div()
                            .id("viz-graph-canvas")
                            .flex_1()
                            .min_w_0()
                            .min_h_0()
                            .relative()
                            .overflow_hidden()
                    .bg(self.theme.color("background"))
                    .cursor_grab()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|s, ev: &MouseDownEvent, _, _| {
                            s.visualizer.dragging_canvas =
                                Some((f32::from(ev.position.x), f32::from(ev.position.y)));
                        }),
                    )
                    .on_mouse_move(cx.listener(|s, ev: &MouseMoveEvent, _, cx| {
                        if let Some((lx, ly)) = s.visualizer.dragging_canvas {
                            if ev.dragging() {
                                let nx = f32::from(ev.position.x);
                                let ny = f32::from(ev.position.y);
                                let (dx, dy) = (nx - lx, ny - ly);
                                s.visualizer.dragging_canvas = Some((nx, ny));
                                if let Some(t) = s.visualizer.active_target_mut() {
                                    t.camera.pan_screen(dx, dy);
                                }
                                cx.notify();
                            } else {
                                s.visualizer.dragging_canvas = None;
                            }
                        }
                    }))
                    .on_mouse_up(
                        MouseButton::Left,
                        cx.listener(|s, _, _, _| {
                            s.visualizer.dragging_canvas = None;
                        }),
                    )
                    .on_scroll_wheel(cx.listener(|s, ev: &ScrollWheelEvent, _, cx| {
                        if !ev.modifiers.control {
                            let dy = f32::from(ev.delta.pixel_delta(px(24.0)).y);
                            if dy != 0.0 {
                                let factor = if dy > 0.0 { 1.10 } else { 0.91 };
                                let vp = s.visualizer.canvas_viewport;
                                let (ox, oy) = s.visualizer.canvas_origin;
                                let w = if vp.0 > 1.0 { vp.0 } else { 520.0 };
                                let h = if vp.1 > 1.0 { vp.1 } else { 320.0 };
                                let sx = (f32::from(ev.position.x) - ox).clamp(0.0, w);
                                let sy = (f32::from(ev.position.y) - oy).clamp(0.0, h);
                                if let Some(t) = s.visualizer.active_target_mut() {
                                    t.camera.zoom_at(w, h, sx, sy, factor);
                                }
                                cx.stop_propagation();
                                cx.notify();
                            }
                        }
                    }))
                    // Painted grid + vector edges + arrowheads
                    .child(
                        canvas(
                            move |bounds, _, _| bounds,
                            move |bounds, _, window, cx| {
                                let bw = f32::from(bounds.size.width);
                                let bh = f32::from(bounds.size.height);
                                let ox = f32::from(bounds.origin.x);
                                let oy = f32::from(bounds.origin.y);

                                if (bw - prev_vp.0).abs() > 1.0 || (bh - prev_vp.1).abs() > 1.0 {
                                    let _ = view_entity.update(cx, |s, cx| {
                                        s.visualizer.canvas_viewport = (bw, bh);
                                        s.visualizer.canvas_origin = (ox, oy);
                                        cx.notify();
                                    });
                                }

                                // 1. Subtle coordinate grid in canvas space (dynamically scaled)
                                let mut step = 80.0_f32;
                                while step * camera.zoom < 32.0 {
                                    step *= 2.0;
                                }
                                let (cmin_x, cmin_y) = camera.canvas_from_screen(bw, bh, 0.0, 0.0);
                                let (cmax_x, cmax_y) = camera.canvas_from_screen(bw, bh, bw, bh);
                                let first_x = (cmin_x / step).floor() * step;
                                let first_y = (cmin_y / step).floor() * step;

                                let mut gx = first_x;
                                while gx <= cmax_x {
                                    let (sx, _) = camera.screen_from_canvas(bw, bh, gx, 0.0);
                                    window.paint_quad(fill(
                                        Bounds::new(
                                            point(px(ox + sx), px(oy)),
                                            size(px(1.0), px(bh)),
                                        ),
                                        grid_color,
                                    ));
                                    gx += step;
                                }
                                let mut gy = first_y;
                                while gy <= cmax_y {
                                    let (_, sy) = camera.screen_from_canvas(bw, bh, 0.0, gy);
                                    window.paint_quad(fill(
                                        Bounds::new(
                                            point(px(ox), px(oy + sy)),
                                            size(px(bw), px(1.0)),
                                        ),
                                        grid_color,
                                    ));
                                    gy += step;
                                }

                                // 2. Batched & viewport-culled edges + arrowheads (<= 4 buckets)
                                let colors = [edge_color, left_color, right_color, back_edge_color];
                                let mut strokes = [
                                    PathBuilder::stroke(px(1.6)),
                                    PathBuilder::stroke(px(1.6)),
                                    PathBuilder::stroke(px(1.6)),
                                    PathBuilder::stroke(px(2.0)),
                                ];
                                let mut heads = [
                                    PathBuilder::fill(),
                                    PathBuilder::fill(),
                                    PathBuilder::fill(),
                                    PathBuilder::fill(),
                                ];
                                let mut has_bucket = [false; 4];
                                let arrow_len = 8.0 * camera.zoom.clamp(0.6, 1.2);
                                let arrow_w = 4.5 * camera.zoom.clamp(0.6, 1.2);

                                for edge in &edges_for_paint {
                                    let (Some(from), Some(to)) = (
                                        layout_for_paint.nodes.get(&edge.from),
                                        layout_for_paint.nodes.get(&edge.to),
                                    ) else {
                                        continue;
                                    };
                                    let bucket = if edge.back_edge {
                                        3
                                    } else if edge.slot == "left" {
                                        1
                                    } else if edge.slot == "right" {
                                        2
                                    } else {
                                        0
                                    };

                                    let (x1, y1, x2, y2) = if edge.back_edge {
                                        (from.center_x(), from.y, to.center_x(), to.y)
                                    } else if is_linked {
                                        (from.right_x(), from.center_y(), to.x, to.center_y())
                                    } else {
                                        (from.center_x(), from.bottom_y(), to.center_x(), to.y)
                                    };

                                    let (sx1, sy1) = camera.screen_from_canvas(bw, bh, x1, y1);
                                    let (sx2, sy2) = camera.screen_from_canvas(bw, bh, x2, y2);
                                    let (ctrl_s, min_y_s) = if edge.back_edge {
                                        let ctrl_x = (x1 + x2) * 0.5;
                                        let ctrl_y = from.y.min(to.y) - 68.0;
                                        let (scx, scy) =
                                            camera.screen_from_canvas(bw, bh, ctrl_x, ctrl_y);
                                        (Some((scx, scy)), sy1.min(sy2).min(scy))
                                    } else {
                                        (None, sy1.min(sy2))
                                    };
                                    let min_x_s = sx1.min(sx2);
                                    let max_x_s = sx1.max(sx2);
                                    let max_y_s = sy1.max(sy2);
                                    if max_x_s < -24.0
                                        || min_x_s > bw + 24.0
                                        || max_y_s < -24.0
                                        || min_y_s > bh + 24.0
                                    {
                                        continue;
                                    }

                                    let p1 = point(px(ox + sx1), px(oy + sy1));
                                    let p2 = point(px(ox + sx2), px(oy + sy2));
                                    has_bucket[bucket] = true;
                                    strokes[bucket].move_to(p1);
                                    let (tip_dx, tip_dy) = if let Some((scx, scy)) = ctrl_s {
                                        strokes[bucket]
                                            .curve_to(p2, point(px(ox + scx), px(oy + scy)));
                                        (sx2 - scx, sy2 - scy)
                                    } else {
                                        strokes[bucket].line_to(p2);
                                        (sx2 - sx1, sy2 - sy1)
                                    };

                                    let len = (tip_dx * tip_dx + tip_dy * tip_dy).sqrt().max(1.0);
                                    let ux = tip_dx / len;
                                    let uy = tip_dy / len;
                                    let bx = ox + sx2 - ux * arrow_len;
                                    let by = oy + sy2 - uy * arrow_len;
                                    let lx = bx - uy * arrow_w;
                                    let ly = by + ux * arrow_w;
                                    let rx = bx + uy * arrow_w;
                                    let ry = by - ux * arrow_w;

                                    heads[bucket].move_to(p2);
                                    heads[bucket].line_to(point(px(lx), px(ly)));
                                    heads[bucket].line_to(point(px(rx), px(ry)));
                                    heads[bucket].close();
                                }

                                for (idx, (stroke, head)) in
                                    strokes.into_iter().zip(heads.into_iter()).enumerate()
                                {
                                    if !has_bucket[idx] {
                                        continue;
                                    }
                                    if let Ok(path) = stroke.build() {
                                        window.paint_path(path, colors[idx]);
                                    }
                                    if let Ok(path) = head.build() {
                                        window.paint_path(path, colors[idx]);
                                    }
                                }
                            },
                        )
                        .absolute()
                        .inset_0(),
                    )
                    // Edge labels
                    .children(edge_labels.into_iter().enumerate().map(
                        |(i, (sx, sy, text, role))| {
                            div()
                                .id(("viz-edge-label", i))
                                .absolute()
                                .left(px(sx - 12.0))
                                .top(px(sy - 9.0))
                                .px(px(4.))
                                .rounded(px(3.))
                                .bg(self.theme.color("background"))
                                .text_xs()
                                .text_color(self.theme.color(role))
                                .child(text)
                        },
                    ))
                    // Interactive Node Cards (viewport-culled)
                    .children(graph.nodes.iter().filter_map(|node| {
                        let rect = graph_layout.nodes.get(&node.object_id)?;
                        let (sx, sy) = camera.screen_from_canvas(vp_w, vp_h, rect.x, rect.y);
                        let sw = rect.w * camera.zoom;
                        let sh = rect.h * camera.zoom;
                        if sx + sw < -32.0 || sx > vp_w + 32.0 || sy + sh < -32.0 || sy > vp_h + 32.0 {
                            return None;
                        }
                        let diff = self
                            .visualizer
                            .node_diff(&target_id, node.object_id, &node.label);
                        let is_selected = selected_id == Some(node.object_id);
                        let is_root = graph.root_id == Some(node.object_id);
                        let border_role = if is_selected {
                            "accent"
                        } else if diff == DiffKind::Added {
                            "green"
                        } else if diff == DiffKind::Modified {
                            "orange"
                        } else if node.color == "red" {
                            "red"
                        } else if is_root {
                            "blue"
                        } else {
                            "border"
                        };
                        let bg = match diff {
                            DiffKind::Added => blend(
                                self.theme.color("dark_background"),
                                self.theme.color("green"),
                                0.16,
                            ),
                            DiffKind::Modified => blend(
                                self.theme.color("dark_background"),
                                self.theme.color("orange"),
                                0.18,
                            ),
                            DiffKind::Unchanged => self.theme.color("dark_background"),
                        };
                        let oid = node.object_id;
                        let rb_color = node.color.clone();
                        let tooltip_text = format_node_hover_tooltip(node);
                        let tooltip_theme = self.theme.clone();
                        let inline_rows = if show_fields {
                            pick_inline_fields(node, 3)
                        } else {
                            Vec::new()
                        };

                        Some(
                            div()
                                .id(("viz-node", oid as usize))
                                .absolute()
                                .left(px(sx))
                                .top(px(sy))
                                .w(px(sw))
                                .h(px(sh))
                                .px(px(6. * camera.zoom.clamp(0.6, 1.2)))
                                .py(px(4. * camera.zoom.clamp(0.6, 1.2)))
                                .rounded(px(6.))
                                .border_1()
                                .border_color(self.theme.color(border_role))
                                .bg(bg)
                                .shadow_sm()
                                .cursor_pointer()
                                .hover(|s| s.border_color(self.theme.color("accent")))
                                .flex()
                                .flex_col()
                                .justify_center()
                                .overflow_hidden()
                                .tooltip(move |_, cx| {
                                    cx.new(|_| Tip {
                                        label: tooltip_text.clone(),
                                        theme: tooltip_theme.clone(),
                                    })
                                    .into()
                                })
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .gap_1()
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .truncate()
                                                .text_sm()
                                                .text_color(self.theme.color("foreground"))
                                                .child(node.label.clone()),
                                        )
                                        .when(!rb_color.is_empty(), |row| {
                                            row.child(
                                                div()
                                                    .size(px(8.))
                                                    .rounded_full()
                                                    .bg(self.theme.color(if rb_color == "red" {
                                                        "red"
                                                    } else {
                                                        "muted"
                                                    })),
                                            )
                                        }),
                                )
                                .child(
                                    div()
                                        .truncate()
                                        .text_xs()
                                        .text_color(self.theme.color("muted"))
                                        .child(node.sublabel.clone()),
                                )
                                .when(!inline_rows.is_empty(), |card| {
                                    card.child(
                                        div()
                                            .mt(px(3.))
                                            .pt(px(3.))
                                            .border_t_1()
                                            .border_color(self.theme.color("subtle_border"))
                                            .flex()
                                            .flex_col()
                                            .gap(px(1.))
                                            .children(inline_rows.into_iter().map(
                                                |(fname, fval, fkind)| {
                                                    div()
                                                        .flex()
                                                        .items_center()
                                                        .justify_between()
                                                        .gap_1()
                                                        .text_xs()
                                                        .child(
                                                            div()
                                                                .text_color(
                                                                    self.theme.color("muted"),
                                                                )
                                                                .child(fname),
                                                        )
                                                        .child(
                                                            div()
                                                                .min_w_0()
                                                                .truncate()
                                                                .text_color(self.theme.color(
                                                                    viz_kind_role(&fkind),
                                                                ))
                                                                .child(fval),
                                                        )
                                                },
                                            )),
                                    )
                                })
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(move |s, _, _, cx| {
                                        if let Some(t) = s.visualizer.active_target_mut() {
                                            t.selected_node = Some(oid);
                                        }
                                        cx.stop_propagation();
                                        cx.notify();
                                    }),
                                ),
                        )
                    })),
                    )
                    // Right-Hand Expandable Node Inspector Drawer
                    .when_some(selected_node, |split, node| {
                        split.child(self.render_node_inspector_drawer(
                            target,
                            &node,
                            &canvas_node_ids,
                            &graph_layout,
                            cx,
                        ))
                    }),
            )
    }

    fn render_node_inspector_drawer(
        &self,
        target: &super::PinnedTarget,
        node: &super::VizNode,
        canvas_node_ids: &BTreeSet<u64>,
        graph_layout: &layout::GraphLayout,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let oid = node.object_id;
        let reroot_label = format!("{}#{}", node.type_name, oid);
        let mut rows: Vec<AnyElement> = Vec::new();
        for (i, field) in node.fields.iter().enumerate() {
            self.push_viz_field_rows(
                target,
                field,
                0,
                format!("f-{oid}-{i}"),
                canvas_node_ids,
                graph_layout,
                &mut rows,
                cx,
            );
        }

        div()
            .id("viz-node-drawer")
            .w(px(276.))
            .flex_shrink_0()
            .h_full()
            .border_l_1()
            .border_color(self.theme.color("border"))
            .bg(self.theme.color("dark_background"))
            .flex()
            .flex_col()
            // Drawer Header
            .child(
                div()
                    .px_3()
                    .py_2()
                    .flex_shrink_0()
                    .border_b_1()
                    .border_color(self.theme.color("subtle_border"))
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_sm()
                                    .text_color(self.theme.color("accent"))
                                    .child(node.label.clone()),
                            )
                            .child(
                                div()
                                    .id("viz-close-detail")
                                    .p(px(2.))
                                    .rounded(px(3.))
                                    .hover(|s| s.bg(self.theme.color("lighter_background")))
                                    .cursor_pointer()
                                    .child(self.icon("close").size(px(12.)))
                                    .on_click(cx.listener(|s, _, _, cx| {
                                        if let Some(t) = s.visualizer.active_target_mut() {
                                            t.selected_node = None;
                                        }
                                        cx.notify();
                                    })),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .text_xs()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_color(self.theme.color("muted"))
                                    .child(node.sublabel.clone()),
                            )
                            .child(
                                div()
                                    .id("viz-reroot")
                                    .px_2()
                                    .py(px(1.))
                                    .rounded(px(4.))
                                    .border_1()
                                    .border_color(self.theme.color("subtle_border"))
                                    .hover(|s| s.bg(self.theme.color("lighter_background")))
                                    .cursor_pointer()
                                    .text_color(self.theme.color("foreground"))
                                    .child("Focus as Root")
                                    .on_click(cx.listener(move |s, _, _, cx| {
                                        s.pin_and_visualize(
                                            format!("obj:{oid}"),
                                            reroot_label.clone(),
                                        );
                                        cx.notify();
                                    })),
                            ),
                    ),
            )
            // Expandable Fields Tree
            .child(
                div()
                    .id("viz-drawer-fields")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .py_1()
                    .when(rows.is_empty(), |s| {
                        s.child(
                            div()
                                .p_3()
                                .text_xs()
                                .text_color(self.theme.color("muted"))
                                .child("No instance fields"),
                        )
                    })
                    .children(rows),
            )
    }

    #[allow(clippy::too_many_arguments)]
    fn push_viz_field_rows(
        &self,
        target: &super::PinnedTarget,
        field: &super::VizField,
        depth: usize,
        row_key: String,
        canvas_node_ids: &BTreeSet<u64>,
        graph_layout: &layout::GraphLayout,
        out: &mut Vec<AnyElement>,
        cx: &mut Context<Self>,
    ) {
        let obj_key = field.object_id.map(|oid| format!("obj:{oid}"));
        let expandable = field.expandable && obj_key.is_some();
        let expanded = obj_key
            .as_ref()
            .is_some_and(|k| target.drawer_expanded.contains(k));
        let jump_target = field
            .object_id
            .filter(|oid| canvas_node_ids.contains(oid));
        let jump_pos = jump_target.and_then(|oid| graph_layout.nodes.get(&oid).copied());
        let toggle_key = obj_key.clone();

        out.push(
            div()
                .id(SharedString::from(row_key.clone()))
                .h(px(26.))
                .pl(px(8. + (depth.min(8) * 14) as f32))
                .pr_2()
                .flex()
                .items_center()
                .gap_1()
                .text_xs()
                .hover(|s| s.bg(self.theme.color("lighter_background")))
                .when(expandable, |r| r.cursor_pointer())
                .child(div().w(px(12.)).flex_shrink_0().when(expandable, |cell| {
                    cell.child(
                        self.icon(if expanded {
                            "chevron-down"
                        } else {
                            "chevron-right"
                        })
                        .size(px(11.))
                        .text_color(self.theme.color("muted")),
                    )
                }))
                .child(
                    div()
                        .flex_shrink_0()
                        .text_color(self.theme.color("muted"))
                        .child(format!("{}:", field.name)),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_color(self.theme.color(viz_kind_role(&field.kind)))
                        .child(field.value.clone()),
                )
                .when_some(jump_target, |row, target_oid| {
                    row.child(
                        div()
                            .id(SharedString::from(format!("jump-{row_key}")))
                            .px(px(4.))
                            .rounded(px(3.))
                            .text_color(self.theme.color("blue"))
                            .hover(|s| s.bg(self.theme.color("selection")))
                            .cursor_pointer()
                            .child("→")
                            .on_click(cx.listener(move |s, _, _, cx| {
                                if let Some(t) = s.visualizer.active_target_mut() {
                                    t.selected_node = Some(target_oid);
                                    if let Some(rect) = jump_pos {
                                        t.camera.center_x = rect.center_x();
                                        t.camera.center_y = rect.center_y();
                                    }
                                }
                                cx.stop_propagation();
                                cx.notify();
                            })),
                    )
                })
                .when_some(toggle_key, |row, key| {
                    row.on_click(cx.listener(move |s, _, _, cx| {
                        let now_expanded = if let Some(t) = s.visualizer.active_target_mut() {
                            if !t.drawer_expanded.remove(&key) {
                                t.drawer_expanded.insert(key.clone());
                                true
                            } else {
                                false
                            }
                        } else {
                            false
                        };
                        if now_expanded && !s.inspection.children.contains_key(&key) {
                            s.request_value_children(&key, 0);
                        }
                        cx.notify();
                    }))
                })
                .into_any_element(),
        );

        if !expanded || depth >= 12 {
            return;
        }
        let Some(ref key) = obj_key else {
            return;
        };
        if let Some(children) = self.inspection.children.get(key) {
            for (ci, child) in children.nodes.iter().enumerate() {
                self.push_inspection_drawer_rows(
                    target,
                    child,
                    depth + 1,
                    format!("{row_key}-c{ci}"),
                    canvas_node_ids,
                    graph_layout,
                    out,
                    cx,
                );
            }
            if children.nodes.is_empty() {
                out.push(
                    div()
                        .h(px(24.))
                        .pl(px(24. + ((depth + 1).min(8) * 14) as f32))
                        .flex()
                        .items_center()
                        .text_xs()
                        .text_color(self.theme.color("muted"))
                        .child("Empty")
                        .into_any_element(),
                );
            }
        } else if !field.preview.is_empty() {
            for (pi, pf) in field.preview.iter().enumerate() {
                self.push_viz_field_rows(
                    target,
                    pf,
                    depth + 1,
                    format!("{row_key}-p{pi}"),
                    canvas_node_ids,
                    graph_layout,
                    out,
                    cx,
                );
            }
        } else {
            out.push(
                div()
                    .h(px(24.))
                    .pl(px(24. + ((depth + 1).min(8) * 14) as f32))
                    .flex()
                    .items_center()
                    .text_xs()
                    .text_color(self.theme.color("muted"))
                    .child("Loading…")
                    .into_any_element(),
            );
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn push_inspection_drawer_rows(
        &self,
        target: &super::PinnedTarget,
        node: &crate::inspection::Node,
        depth: usize,
        row_key: String,
        canvas_node_ids: &BTreeSet<u64>,
        graph_layout: &layout::GraphLayout,
        out: &mut Vec<AnyElement>,
        cx: &mut Context<Self>,
    ) {
        let id = node.id.clone();
        let expandable = node.expandable;
        let expanded = target.drawer_expanded.contains(&id);
        let jump_target = node
            .object_id
            .filter(|oid| canvas_node_ids.contains(oid));
        let jump_pos = jump_target.and_then(|oid| graph_layout.nodes.get(&oid).copied());
        let toggle_id = id.clone();

        out.push(
            div()
                .id(SharedString::from(row_key.clone()))
                .h(px(26.))
                .pl(px(8. + (depth.min(8) * 14) as f32))
                .pr_2()
                .flex()
                .items_center()
                .gap_1()
                .text_xs()
                .hover(|s| s.bg(self.theme.color("lighter_background")))
                .when(expandable, |r| r.cursor_pointer())
                .child(div().w(px(12.)).flex_shrink_0().when(expandable, |cell| {
                    cell.child(
                        self.icon(if expanded {
                            "chevron-down"
                        } else {
                            "chevron-right"
                        })
                        .size(px(11.))
                        .text_color(self.theme.color("muted")),
                    )
                }))
                .child(
                    div()
                        .flex_shrink_0()
                        .text_color(self.theme.color("muted"))
                        .child(format!("{}:", node.name)),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_color(self.theme.color(viz_kind_role(&node.kind)))
                        .child(node.summary.clone()),
                )
                .when_some(jump_target, |row, target_oid| {
                    row.child(
                        div()
                            .id(SharedString::from(format!("jump-{row_key}")))
                            .px(px(4.))
                            .rounded(px(3.))
                            .text_color(self.theme.color("blue"))
                            .hover(|s| s.bg(self.theme.color("selection")))
                            .cursor_pointer()
                            .child("→")
                            .on_click(cx.listener(move |s, _, _, cx| {
                                if let Some(t) = s.visualizer.active_target_mut() {
                                    t.selected_node = Some(target_oid);
                                    if let Some(rect) = jump_pos {
                                        t.camera.center_x = rect.center_x();
                                        t.camera.center_y = rect.center_y();
                                    }
                                }
                                cx.stop_propagation();
                                cx.notify();
                            })),
                    )
                })
                .when(expandable, |row| {
                    row.on_click(cx.listener(move |s, _, _, cx| {
                        let now_expanded = if let Some(t) = s.visualizer.active_target_mut() {
                            if !t.drawer_expanded.remove(&toggle_id) {
                                t.drawer_expanded.insert(toggle_id.clone());
                                true
                            } else {
                                false
                            }
                        } else {
                            false
                        };
                        if now_expanded && !s.inspection.children.contains_key(&toggle_id) {
                            s.request_value_children(&toggle_id, 0);
                        }
                        cx.notify();
                    }))
                })
                .into_any_element(),
        );

        if expandable && expanded {
            if let Some(children) = self.inspection.children.get(&id) {
                for (ci, child) in children.nodes.iter().enumerate() {
                    self.push_inspection_drawer_rows(
                        target,
                        child,
                        depth + 1,
                        format!("{row_key}-c{ci}"),
                        canvas_node_ids,
                        graph_layout,
                        out,
                        cx,
                    );
                }
            } else {
                out.push(
                    div()
                        .h(px(24.))
                        .pl(px(24. + ((depth + 1).min(8) * 14) as f32))
                        .flex()
                        .items_center()
                        .text_xs()
                        .text_color(self.theme.color("muted"))
                        .child("Loading…")
                        .into_any_element(),
                );
            }
        }
    }
}

fn viz_kind_role(kind: &str) -> &'static str {
    match kind {
        "string" => "green",
        "number" | "boolean" => "orange",
        "null" | "reference" => "muted",
        "error" => "red",
        _ => "foreground",
    }
}

fn format_node_hover_tooltip(node: &super::VizNode) -> String {
    let mut lines = Vec::new();
    lines.push(format!("{} ({})", node.label, node.sublabel));
    for f in &node.fields {
        lines.push(format!("{}: {}", f.name, f.value));
        for pf in &f.preview {
            lines.push(format!("  {}: {}", pf.name, pf.value));
        }
    }
    lines.join("\n")
}

fn pick_inline_fields(node: &super::VizNode, limit: usize) -> Vec<(String, String, String)> {
    let mut out = Vec::new();
    // If a payload field has 1-level preview (e.g. data: Book #452), show its fields first!
    for f in &node.fields {
        if !f.preview.is_empty() {
            for pf in &f.preview {
                if out.len() >= limit {
                    return out;
                }
                out.push((pf.name.clone(), pf.value.clone(), pf.kind.clone()));
            }
            if !out.is_empty() {
                return out;
            }
        }
    }
    for f in &node.fields {
        if out.len() >= limit {
            break;
        }
        if matches!(f.kind.as_str(), "number" | "boolean" | "string") {
            out.push((f.name.clone(), f.value.clone(), f.kind.clone()));
        }
    }
    if out.is_empty() {
        for f in node.fields.iter().take(limit) {
            out.push((f.name.clone(), f.value.clone(), f.kind.clone()));
        }
    }
    out
}

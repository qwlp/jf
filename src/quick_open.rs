//! RAD Debugger-inspired fuzzy Quick-Open lister (Ctrl+P).
use crate::{fuzzy, *};
use std::{collections::HashSet, path::PathBuf};

struct QuickMatch {
    file_idx: usize,
    score: i32,
    name_positions: Vec<usize>,
    dir_positions: Vec<usize>,
}

pub struct QuickOpen {
    query: Entity<TextInput>,
    all_files: Vec<(fuzzy::IndexedFile, bool)>,
    matches: Vec<QuickMatch>,
    selected: usize,
    target_line: Option<usize>,
    scroll: UniformListScrollHandle,
    focus_pending: bool,
    _subscription: Subscription,
}

impl QuickOpen {
    fn refresh(&mut self, cx: &App) {
        let raw = self.query.read(cx).content.to_string();
        let (file_query, line_num) = match raw.rsplit_once(':') {
            Some((left, right)) if !right.is_empty() && right.chars().all(|c| c.is_ascii_digit()) => {
                (left.trim(), right.parse::<usize>().ok())
            }
            _ => (raw.trim(), None),
        };
        self.target_line = line_num;
        let matcher = fuzzy::FuzzyMatcher::new(file_query);
        let empty = matcher.is_empty();

        let mut scored = Vec::new();
        for (file_idx, (f, is_open)) in self.all_files.iter().enumerate() {
            if let Some(m) = matcher.score(&f.display) {
                let open_bonus = if *is_open && empty {
                    100
                } else if *is_open {
                    12
                } else {
                    0
                };
                let name_offset = f.display.len().saturating_sub(f.name.len());
                let name_positions = m
                    .positions
                    .iter()
                    .filter_map(|&p| p.checked_sub(name_offset))
                    .collect();
                let dir_positions = m
                    .positions
                    .iter()
                    .copied()
                    .filter(|&p| p < f.dir.len())
                    .collect();
                scored.push(QuickMatch {
                    file_idx,
                    score: m.score + open_bonus,
                    name_positions,
                    dir_positions,
                });
            }
        }
        let all_files = &self.all_files;
        scored.sort_by(|a, b| {
            b.score
                .cmp(&a.score)
                .then_with(|| all_files[a.file_idx].0.display.cmp(&all_files[b.file_idx].0.display))
        });
        self.matches = scored;
        self.selected = 0;
        self.scroll.scroll_to_item(0, ScrollStrategy::Top);
    }
}

impl Debugger {
    pub(super) fn show_quick_open(&mut self, cx: &mut Context<Self>) {
        if self.quick_open.is_some() {
            return;
        }
        self.file_picker = None;
        self.menu = None;

        let mut roots = Vec::new();
        if let Ok(cwd) = std::env::current_dir() {
            roots.push(cwd);
        }
        let src_root = PathBuf::from(&self.source_root);
        if src_root.exists() {
            roots.push(src_root);
        }

        // Start immediately with currently open files, then merge full workspace index asynchronously.
        let mut initial_files = Vec::with_capacity(self.open_files.len());
        let mut open_set: HashSet<String> = HashSet::with_capacity(self.open_files.len() * 2);
        for buf in &self.open_files {
            open_set.insert(buf.path.clone());
            if let Some(canon) = &buf.canonical_path {
                open_set.insert(canon.to_string_lossy().into_owned());
            }
            let p = PathBuf::from(&buf.path);
            let name = p
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned();
            let dir = p
                .parent()
                .map(|d| d.to_string_lossy().into_owned())
                .unwrap_or_default();
            initial_files.push((
                fuzzy::IndexedFile {
                    path: p,
                    display: buf.path.clone(),
                    name,
                    dir,
                },
                true,
            ));
        }

        let query = cx.new(|cx| {
            TextInput::new("", cx).with_placeholder("Quick open file (fuzzy, or file:line)…")
        });
        let subscription = cx.observe(&query, |s, _, cx| {
            if let Some(qo) = &mut s.quick_open {
                qo.refresh(cx);
            }
            cx.notify();
        });
        let mut qo = QuickOpen {
            query,
            all_files: initial_files,
            matches: Vec::new(),
            selected: 0,
            target_line: None,
            scroll: UniformListScrollHandle::new(),
            focus_pending: true,
            _subscription: subscription,
        };
        qo.refresh(cx);
        self.quick_open = Some(qo);
        cx.notify();

        let bg = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            let indexed = bg
                .spawn(async move { fuzzy::index_workspace_files(&roots, 2500) })
                .await;
            let _ = this.update(cx, |this, cx| {
                let Some(qo) = &mut this.quick_open else {
                    return;
                };
                let mut merged: Vec<(fuzzy::IndexedFile, bool)> = indexed
                    .into_iter()
                    .map(|f| {
                        let is_open = open_set.contains(&f.display)
                            || open_set.contains(f.path.to_string_lossy().as_ref());
                        (f, is_open)
                    })
                    .collect();
                for buf in &this.open_files {
                    let p = PathBuf::from(&buf.path);
                    if !merged.iter().any(|(f, _)| {
                        f.display == buf.path
                            || f.path == p
                            || buf.canonical_path.as_ref() == Some(&f.path)
                    }) {
                        let name = p
                            .file_name()
                            .unwrap_or_default()
                            .to_string_lossy()
                            .into_owned();
                        let dir = p
                            .parent()
                            .map(|d| d.to_string_lossy().into_owned())
                            .unwrap_or_default();
                        merged.push((
                            fuzzy::IndexedFile {
                                path: p,
                                display: buf.path.clone(),
                                name,
                                dir,
                            },
                            true,
                        ));
                    }
                }
                qo.all_files = merged;
                qo.refresh(cx);
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn close_quick_open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.quick_open = None;
        window.focus(&self.focus);
        cx.notify();
    }

    pub(super) fn accept_quick_open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(qo) = &self.quick_open else {
            return;
        };
        let target_line = qo.target_line;
        let query_text = qo.query.read(cx).content.trim().to_string();
        if query_text.starts_with(':') {
            if let Some(line) = target_line {
                self.layout.activate(dock::Tab::Source);
                self.jump_to_source_line(line);
                self.close_quick_open(window, cx);
                return;
            }
        }
        let Some(m) = qo.matches.get(qo.selected) else {
            return;
        };
        let path_str = qo.all_files[m.file_idx].0.path.to_string_lossy().into_owned();
        self.close_quick_open(window, cx);
        self.open_source_path(&path_str, cx);
        self.layout.activate(dock::Tab::Source);
        if let Some(line) = target_line {
            self.jump_to_source_line(line);
        }
        cx.notify();
    }

    pub(super) fn render_quick_open(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let qo = self.quick_open.as_mut().unwrap();
        if qo.focus_pending {
            qo.focus_pending = false;
            window.focus(&qo.query.focus_handle(cx));
        }
        let query = qo.query.clone();
        let count = qo.matches.len();
        let total = qo.all_files.len();
        let scroll = qo.scroll.clone();
        let rows = uniform_list(
            "quick-open-list",
            count,
            cx.processor(|s, range: std::ops::Range<usize>, _, cx| {
                let accent = s.theme.color("accent");
                range
                    .map(|index| {
                        let qo = s.quick_open.as_ref().unwrap();
                        let m = &qo.matches[index];
                        let (entry, is_open) = &qo.all_files[m.file_idx];
                        let selected = qo.selected == index;
                        let is_open = *is_open;
                        div()
                            .id(("quick-open-row", index))
                            .debug_selector(move || format!("quick-open-row-{index}"))
                            .h(px(30.))
                            .w_full()
                            .px_3()
                            .flex()
                            .items_center()
                            .gap_2()
                            .cursor_pointer()
                            .bg(s.theme.color(if selected {
                                "selection"
                            } else {
                                "background"
                            }))
                            .hover(|st| st.bg(s.theme.color("lighter_background")))
                            .child(
                                s.icon("file")
                                    .size(px(14.))
                                    .text_color(s.theme.color(if is_open {
                                        "accent"
                                    } else {
                                        "muted"
                                    })),
                            )
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .text_color(s.theme.color("foreground"))
                                    .child(fuzzy::highlighted_text(
                                        &entry.name,
                                        &m.name_positions,
                                        accent,
                                    )),
                            )
                            .when(!entry.dir.is_empty(), |row| {
                                row.child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .truncate()
                                        .text_xs()
                                        .text_color(s.theme.color("muted"))
                                        .child(fuzzy::highlighted_text(
                                            &entry.dir,
                                            &m.dir_positions,
                                            accent,
                                        )),
                                )
                            })
                            .when(is_open, |row| {
                                row.child(
                                    div()
                                        .px_1()
                                        .rounded(px(3.))
                                        .text_xs()
                                        .bg(s.theme.color("lighter_background"))
                                        .text_color(s.theme.color("accent"))
                                        .child("Open"),
                                )
                            })
                            .on_click(cx.listener(move |s, _, window, cx| {
                                if let Some(qo) = &mut s.quick_open {
                                    qo.selected = index;
                                }
                                s.accept_quick_open(window, cx);
                                cx.stop_propagation();
                            }))
                    })
                    .collect::<Vec<_>>()
            }),
        )
        .track_scroll(scroll)
        .w_full()
        .flex_1()
        .min_h_0();

        div()
            .id("quick-open-overlay")
            .debug_selector(|| "quick-open-overlay".into())
            .absolute()
            .inset_0()
            .pt(px(56.))
            .flex()
            .flex_col()
            .items_center()
            .bg(rgba(0x00000078))
            .occlude()
            .on_click(cx.listener(|s, _, window, cx| s.close_quick_open(window, cx)))
            .on_action(cx.listener(|s, _: &SendCommand, window, cx| {
                s.accept_quick_open(window, cx);
                cx.stop_propagation();
            }))
            .on_action(cx.listener(|s, _: &DismissMenu, window, cx| {
                s.close_quick_open(window, cx);
                cx.stop_propagation();
            }))
            .capture_key_down(cx.listener(|s, event: &KeyDownEvent, window, cx| {
                let key = event.keystroke.key.as_str();
                if key == "escape" {
                    s.close_quick_open(window, cx);
                } else if key == "enter" {
                    s.accept_quick_open(window, cx);
                } else if key == "up" {
                    if let Some(qo) = &mut s.quick_open {
                        qo.selected = qo.selected.saturating_sub(1);
                        qo.scroll
                            .scroll_to_item(qo.selected, ScrollStrategy::Center);
                    }
                } else if key == "down" {
                    if let Some(qo) = &mut s.quick_open {
                        qo.selected = (qo.selected + 1).min(qo.matches.len().saturating_sub(1));
                        qo.scroll
                            .scroll_to_item(qo.selected, ScrollStrategy::Center);
                    }
                } else {
                    return;
                }
                cx.stop_propagation();
                window.prevent_default();
                cx.notify();
            }))
            .child(
                div()
                    .id("quick-open-dialog")
                    .w(px(640.))
                    .max_w(relative(0.92))
                    .h(px(420.))
                    .max_h(relative(0.75))
                    .flex()
                    .flex_col()
                    .min_h_0()
                    .rounded(px(6.))
                    .shadow_lg()
                    .border_1()
                    .border_color(self.theme.color("border"))
                    .bg(self.theme.color("background"))
                    .on_click(|_, _, cx| cx.stop_propagation())
                    .child(
                        div()
                            .p_2()
                            .px_3()
                            .flex()
                            .items_center()
                            .gap_2()
                            .bg(self.theme.color("dark_background"))
                            .border_b_1()
                            .border_color(self.theme.color("border"))
                            .child(
                                self.icon("search")
                                    .size(px(15.))
                                    .text_color(self.theme.color("accent")),
                            )
                            .child(div().flex_1().min_w_0().child(query))
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(self.theme.color("muted"))
                                    .child(format!("{count} / {total}")),
                            ),
                    )
                    .when(count == 0, |panel| {
                        panel.child(
                            div()
                                .p_6()
                                .flex()
                                .flex_col()
                                .items_center()
                                .gap_1()
                                .text_xs()
                                .text_color(self.theme.color("muted"))
                                .child("No matching Java files"),
                        )
                    })
                    .child(rows)
                    .child(
                        div()
                            .h(px(28.))
                            .flex_shrink_0()
                            .px_3()
                            .flex()
                            .items_center()
                            .justify_between()
                            .text_xs()
                            .text_color(self.theme.color("muted"))
                            .bg(self.theme.color("dark_background"))
                            .border_t_1()
                            .border_color(self.theme.color("subtle_border"))
                            .child("↑↓ navigate, Enter open, file:line to jump")
                            .child("Esc close"),
                    ),
            )
    }
}

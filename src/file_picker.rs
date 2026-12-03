//! A themed, keyboard-accessible source browser with breadcrumbs, fuzzy filtering, and live preview.
use crate::{fuzzy, *};
use std::path::{Path, PathBuf};

#[derive(Clone)]
struct Entry {
    path: PathBuf,
    name: String,
    directory: bool,
    size: Option<u64>,
    positions: Vec<usize>,
}

struct FilePreview {
    path: PathBuf,
    lines: Vec<SharedString>,
    highlights: Vec<Vec<(std::ops::Range<usize>, &'static str)>>,
}

pub struct Picker {
    directory: PathBuf,
    location: Entity<TextInput>,
    filter: Entity<TextInput>,
    entries: Vec<Entry>,
    visible: Vec<Entry>,
    selected: usize,
    java_only: bool,
    hidden: bool,
    error: Option<String>,
    history: Vec<PathBuf>,
    history_index: usize,
    preview: Option<FilePreview>,
    scroll: UniformListScrollHandle,
    focus_pending: bool,
    _subscription: Subscription,
}

fn format_size(bytes: u64) -> String {
    if bytes < 1024 {
        format!("{bytes} B")
    } else if bytes < 1024 * 1024 {
        format!("{:.1} KB", bytes as f64 / 1024.0)
    } else {
        format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
    }
}

impl Picker {
    fn refresh(&mut self, cx: &App) {
        let query = self.filter.read(cx).content.to_string();
        let matcher = fuzzy::FuzzyMatcher::new(&query);
        let mut matched: Vec<(i32, Entry)> = self
            .entries
            .iter()
            .filter(|entry| {
                (self.hidden || !entry.name.starts_with('.'))
                    && (entry.directory
                        || !self.java_only
                        || entry.path.extension().is_some_and(|e| e == "java"))
            })
            .filter_map(|entry| {
                let m = matcher.score(&entry.name)?;
                let mut e = entry.clone();
                e.positions = m.positions;
                Some((m.score, e))
            })
            .collect();
        if !matcher.is_empty() {
            matched.sort_by(|a, b| {
                b.0.cmp(&a.0)
                    .then_with(|| (!a.1.directory).cmp(&(!b.1.directory)))
                    .then_with(|| a.1.name.to_lowercase().cmp(&b.1.name.to_lowercase()))
            });
        }
        self.visible = matched.into_iter().map(|(_, e)| e).collect();
        self.selected = 0;
        self.scroll.scroll_to_item(0, ScrollStrategy::Top);
        self.update_preview();
    }

    fn update_preview(&mut self) {
        use std::io::BufRead;
        let Some(entry) = self.visible.get(self.selected) else {
            self.preview = None;
            return;
        };
        if entry.directory {
            self.preview = None;
            return;
        }
        if self
            .preview
            .as_ref()
            .is_some_and(|p| p.path == entry.path)
        {
            return;
        }
        let Ok(file) = std::fs::File::open(&entry.path) else {
            self.preview = None;
            return;
        };
        let mut reader = std::io::BufReader::new(file);
        let mut snippet = String::new();
        let mut line_buf = String::new();
        for _ in 0..40 {
            line_buf.clear();
            match reader.read_line(&mut line_buf) {
                Ok(0) | Err(_) => break,
                Ok(_) => {
                    snippet.push_str(&line_buf);
                    if snippet.len() >= 32 * 1024 {
                        break;
                    }
                }
            }
        }
        let is_java = entry.path.extension().is_some_and(|e| e == "java");
        let (lines, highlights) = if is_java {
            tokenize_java_source(&snippet)
        } else {
            let ls: Vec<SharedString> = snippet
                .lines()
                .map(|l| SharedString::from(l.replace('\t', "    ")))
                .collect();
            let hs = vec![Vec::new(); ls.len()];
            (ls, hs)
        };
        self.preview = Some(FilePreview {
            path: entry.path.clone(),
            lines,
            highlights,
        });
    }
}

impl Debugger {
    pub(super) fn show_file_picker(&mut self, cx: &mut Context<Self>) {
        if self.file_picker.is_some() {
            return;
        }
        self.quick_open = None;
        let directory = Path::new(&self.source_path)
            .canonicalize()
            .ok()
            .and_then(|p| p.parent().map(Path::to_path_buf))
            .or_else(|| std::env::current_dir().ok())
            .unwrap_or_else(|| PathBuf::from("/"));
        let location = cx.new(|cx| TextInput::new(&directory.to_string_lossy(), cx));
        let filter = cx.new(|cx| TextInput::new("", cx).with_placeholder("Fuzzy filter files…"));
        let subscription = cx.observe(&filter, |s, _, cx| {
            if let Some(picker) = &mut s.file_picker {
                picker.refresh(cx);
            }
            cx.notify();
        });
        self.file_picker = Some(Picker {
            directory: directory.clone(),
            location,
            filter,
            entries: vec![],
            visible: vec![],
            selected: 0,
            java_only: true,
            hidden: false,
            error: None,
            history: vec![],
            history_index: 0,
            preview: None,
            scroll: UniformListScrollHandle::new(),
            focus_pending: true,
            _subscription: subscription,
        });
        self.picker_directory(directory, true, cx);
        self.menu = None;
        cx.notify();
    }

    fn picker_directory(&mut self, path: PathBuf, remember: bool, cx: &mut Context<Self>) {
        let result = (|| -> std::io::Result<(PathBuf, Vec<Entry>)> {
            let path = path.canonicalize()?;
            let mut entries = Vec::new();
            for entry in std::fs::read_dir(&path)? {
                let entry = entry?;
                let Ok(file_type) = entry.file_type() else {
                    continue;
                };
                let (is_dir, is_file, size) = if file_type.is_symlink() {
                    let Ok(metadata) = std::fs::metadata(entry.path()) else {
                        continue;
                    };
                    (
                        metadata.is_dir(),
                        metadata.is_file(),
                        metadata.is_file().then(|| metadata.len()),
                    )
                } else {
                    let size = if file_type.is_file() {
                        entry.metadata().ok().map(|m| m.len())
                    } else {
                        None
                    };
                    (file_type.is_dir(), file_type.is_file(), size)
                };
                if !is_dir && !is_file {
                    continue;
                }
                entries.push(Entry {
                    path: entry.path(),
                    name: entry.file_name().to_string_lossy().into_owned(),
                    directory: is_dir,
                    size,
                    positions: Vec::new(),
                });
            }
            entries.sort_by_cached_key(|e| (!e.directory, e.name.to_lowercase(), e.name.clone()));
            Ok((path, entries))
        })();
        let Some(picker) = &mut self.file_picker else {
            return;
        };
        match result {
            Ok((path, entries)) => {
                if remember && picker.history.get(picker.history_index) != Some(&path) {
                    if !picker.history.is_empty() {
                        picker.history.truncate(picker.history_index + 1);
                    }
                    picker.history.push(path.clone());
                    picker.history_index = picker.history.len() - 1;
                }
                picker.location = cx.new(|cx| TextInput::new(&path.to_string_lossy(), cx));
                // Replacing the text rather than the filter entity retains its observer.
                picker
                    .filter
                    .update(cx, |input, cx| input.set_content("", cx));
                picker.directory = path;
                picker.entries = entries;
                picker.error = None;
                picker.refresh(cx);
                picker.focus_pending = true;
            }
            Err(error) => picker.error = Some(format!("Cannot open folder: {error}")),
        }
        cx.notify();
    }

    pub(super) fn close_file_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.file_picker = None;
        window.focus(&self.focus);
        cx.notify();
    }

    pub(super) fn accept_file_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(picker) = &self.file_picker else {
            return;
        };
        let path = if picker.location.focus_handle(cx).is_focused(window) {
            let text = picker.location.read(cx).content.to_string();
            let path = if let Some(tail) = text.strip_prefix("~/") {
                PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(tail)
            } else {
                PathBuf::from(text)
            };
            if path.is_absolute() {
                path
            } else {
                picker.directory.join(path)
            }
        } else if let Some(entry) = picker.visible.get(picker.selected) {
            entry.path.clone()
        } else {
            return;
        };
        if path.is_dir() {
            self.picker_directory(path, true, cx);
            return;
        }
        // Keep the dialog and the previous source intact when a file cannot be read.
        let source = match std::fs::read_to_string(&path) {
            Ok(s) => s,
            Err(error) => {
                if let Some(picker) = &mut self.file_picker {
                    picker.error = Some(format!("Cannot open file: {error}"));
                }
                cx.notify();
                return;
            }
        };
        let path_str = path.to_string_lossy().into_owned();
        self.fields[6] = cx.new(|cx| TextInput::new(&path_str, cx));
        self.reset_motion();
        let class = source_class(&path_str, &source);
        self.open_or_activate_buffer(path_str, class, source, true);
        self.tab = "Source".into();
        self.status = format!("Source loaded: {}", self.value(2, cx));
        self.sync_target_for_active_source(true, false, cx);
        self.path_open = false;
        self.layout.activate(dock::Tab::Source);
        self.persist_layout();
        self.close_file_picker(window, cx);
    }

    fn picker_command(&mut self, command: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(picker) = &mut self.file_picker else {
            return;
        };
        let path = match command {
            "parent" => picker.directory.parent().map(Path::to_path_buf),
            "back" if picker.history_index > 0 => {
                picker.history_index -= 1;
                let path = picker.history[picker.history_index].clone();
                self.picker_directory(path, false, cx);
                return;
            }
            "forward" if picker.history_index + 1 < picker.history.len() => {
                picker.history_index += 1;
                let path = picker.history[picker.history_index].clone();
                self.picker_directory(path, false, cx);
                return;
            }
            "home" => std::env::var_os("HOME").map(PathBuf::from),
            "project" => std::env::current_dir().ok(),
            "hidden" => {
                picker.hidden = !picker.hidden;
                picker.refresh(cx);
                None
            }
            "java" => {
                picker.java_only = !picker.java_only;
                picker.refresh(cx);
                None
            }
            "cancel" => {
                self.close_file_picker(window, cx);
                return;
            }
            "open" => {
                self.accept_file_picker(window, cx);
                return;
            }
            _ => None,
        };
        if let Some(path) = path {
            self.picker_directory(path, true, cx);
        }
        cx.notify();
    }

    fn picker_button(
        &self,
        icon: &str,
        tip: &str,
        action: &'static str,
        active: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let tip = tip.to_owned();
        let theme = self.theme.clone();
        div()
            .id(SharedString::from(format!("picker-button-{action}")))
            .debug_selector(move || format!("picker-{action}"))
            .size(px(28.))
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .rounded(px(4.))
            .bg(self
                .theme
                .color(if active { "selection" } else { "background" }))
            .hover(|s| s.bg(self.theme.color("selection")))
            .child(self.icon(icon).size(px(15.)))
            .tooltip(move |_, cx| {
                cx.new(|_| Tip {
                    label: tip.clone(),
                    theme: theme.clone(),
                })
                .into()
            })
            .on_click(cx.listener(move |s, _, window, cx| {
                s.picker_command(action, window, cx);
                cx.stop_propagation();
            }))
    }

    pub(super) fn render_file_picker(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let picker = self.file_picker.as_mut().unwrap();
        if picker.focus_pending {
            picker.focus_pending = false;
            window.focus(&picker.filter.focus_handle(cx));
        }
        let directory_path = picker.directory.clone();
        let directory = picker.directory.to_string_lossy().into_owned();
        let location = picker.location.clone();
        let filter = picker.filter.clone();
        let count = picker.visible.len();
        let java_only = picker.java_only;
        let hidden = picker.hidden;
        let error = picker.error.clone();
        let scroll = picker.scroll.clone();
        let selected = picker
            .visible
            .get(picker.selected)
            .map(|entry| entry.name.clone())
            .unwrap_or_default();
        let preview_lines: Vec<(SharedString, Vec<(std::ops::Range<usize>, &'static str)>)> =
            picker
                .preview
                .as_ref()
                .map(|p| {
                    p.lines
                        .iter()
                        .cloned()
                        .zip(p.highlights.iter().cloned())
                        .collect()
                })
                .unwrap_or_default();
        let preview_title = picker
            .preview
            .as_ref()
            .and_then(|p| p.path.file_name())
            .map(|n| n.to_string_lossy().into_owned());

        // Build clickable breadcrumb segments from the current directory.
        let mut breadcrumbs: Vec<(String, PathBuf)> = Vec::new();
        let mut acc = PathBuf::new();
        for comp in directory_path.components() {
            acc.push(comp);
            let label = match comp {
                std::path::Component::RootDir => "/".into(),
                _ => comp.as_os_str().to_string_lossy().into_owned(),
            };
            breadcrumbs.push((label, acc.clone()));
        }
        if breadcrumbs.len() > 5 {
            let start = breadcrumbs.len() - 5;
            breadcrumbs = breadcrumbs.split_off(start);
        }

        let rows = uniform_list(
            "file-picker-list",
            count,
            cx.processor(|s, range: std::ops::Range<usize>, _, cx| {
                let accent = s.theme.color("accent");
                range
                    .map(|index| {
                        let picker = s.file_picker.as_ref().unwrap();
                        let entry = &picker.visible[index];
                        div()
                            .id(("picker-entry", index))
                            .debug_selector(move || format!("picker-row-{index}"))
                            .h(px(29.))
                            .w_full()
                            .px_3()
                            .flex()
                            .items_center()
                            .gap_2()
                            .cursor_pointer()
                            .bg(s.theme.color(if picker.selected == index {
                                "selection"
                            } else {
                                "background"
                            }))
                            .hover(|style| style.bg(s.theme.color("lighter_background")))
                            .child(
                                s.icon(if entry.directory { "folder" } else { "file" })
                                    .size(px(15.))
                                    .text_color(s.theme.color(if entry.directory {
                                        "blue"
                                    } else {
                                        "muted"
                                    })),
                            )
                            .child(div().flex_1().min_w_0().truncate().child(
                                fuzzy::highlighted_text(&entry.name, &entry.positions, accent),
                            ))
                            .when_some(entry.size, |row, size| {
                                row.child(
                                    div()
                                        .text_xs()
                                        .text_color(s.theme.color("muted"))
                                        .child(format_size(size)),
                                )
                            })
                            .when(entry.directory, |row| {
                                row.child(
                                    s.icon("chevron-right")
                                        .size(px(12.))
                                        .text_color(s.theme.color("muted")),
                                )
                            })
                            .on_click(cx.listener(move |s, event: &ClickEvent, window, cx| {
                                if let Some(picker) = &mut s.file_picker {
                                    picker.selected = index;
                                    picker.update_preview();
                                    window.focus(&picker.filter.focus_handle(cx));
                                }
                                if matches!(event, ClickEvent::Mouse(mouse) if mouse.up.click_count >= 2)
                                {
                                    if let Some(picker) = &s.file_picker {
                                        window.focus(&picker.filter.focus_handle(cx));
                                    }
                                    s.accept_file_picker(window, cx);
                                }
                                cx.stop_propagation();
                                cx.notify();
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
            .id("file-picker-overlay")
            .debug_selector(|| "file-picker-overlay".into())
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .bg(rgba(0x00000090))
            .occlude()
            .on_action(cx.listener(|s, _: &SendCommand, window, cx| {
                s.accept_file_picker(window, cx);
                cx.stop_propagation();
            }))
            .on_action(cx.listener(|s, _: &DismissMenu, window, cx| {
                s.close_file_picker(window, cx);
                cx.stop_propagation();
            }))
            .on_action(|_: &Continue, _, cx| cx.stop_propagation())
            .on_action(|_: &StepOver, _, cx| cx.stop_propagation())
            .on_action(|_: &StepInto, _, cx| cx.stop_propagation())
            .on_action(|_: &StepOut, _, cx| cx.stop_propagation())
            .on_action(|_: &StepInstruction, _, cx| cx.stop_propagation())
            .on_action(|_: &Pause, _, cx| cx.stop_propagation())
            .on_action(|_: &NativeLine, _, cx| cx.stop_propagation())
            .on_action(|_: &NativeReturn, _, cx| cx.stop_propagation())
            .on_action(|_: &NativeRunTo, _, cx| cx.stop_propagation())
            .on_action(|_: &ZoomIn, _, cx| cx.stop_propagation())
            .on_action(|_: &ZoomOut, _, cx| cx.stop_propagation())
            .on_action(|_: &ResetZoom, _, cx| cx.stop_propagation())
            .on_click(cx.listener(|s, _, window, cx| s.close_file_picker(window, cx)))
            .capture_key_down(cx.listener(|s, event: &KeyDownEvent, window, cx| {
                let key = event.keystroke.key.as_str();
                let modifiers = event.keystroke.modifiers;
                if key == "escape" {
                    s.close_file_picker(window, cx);
                } else if key == "enter" {
                    s.accept_file_picker(window, cx);
                } else if modifiers.alt && key == "up" {
                    s.picker_command("parent", window, cx);
                } else if modifiers.alt && key == "left" {
                    s.picker_command("back", window, cx);
                } else if modifiers.alt && key == "right" {
                    s.picker_command("forward", window, cx);
                } else if modifiers.control && (key == "l" || key == "f") {
                    if let Some(picker) = &s.file_picker {
                        window.focus(&if key == "l" {
                            picker.location.focus_handle(cx)
                        } else {
                            picker.filter.focus_handle(cx)
                        });
                    }
                } else if ["up", "down"].contains(&key) {
                    if let Some(picker) = &mut s.file_picker {
                        if key == "up" {
                            picker.selected = picker.selected.saturating_sub(1);
                        } else {
                            picker.selected =
                                (picker.selected + 1).min(picker.visible.len().saturating_sub(1));
                        }
                        picker
                            .scroll
                            .scroll_to_item(picker.selected, ScrollStrategy::Center);
                        picker.update_preview();
                    }
                } else if key.starts_with('f') && key[1..].parse::<u8>().is_ok() {
                    // Do not run debugger shortcuts behind a modal dialog.
                } else {
                    return;
                }
                cx.stop_propagation();
                window.prevent_default();
                cx.notify();
            }))
            .child(
                div()
                    .id("file-picker-dialog")
                    .debug_selector(|| "file-picker-dialog".into())
                    .w(px(920.))
                    .max_w(relative(0.94))
                    .h(px(580.))
                    .max_h(relative(0.9))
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
                            .h(px(40.))
                            .flex_shrink_0()
                            .px_3()
                            .flex()
                            .items_center()
                            .gap_2()
                            .bg(self.theme.color("dark_background"))
                            .border_b_1()
                            .border_color(self.theme.color("subtle_border"))
                            .child(
                                self.icon("folder")
                                    .size(px(16.))
                                    .text_color(self.theme.color("blue")),
                            )
                            .child(div().text_sm().child("Open file"))
                            .child(div().flex_1())
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(self.theme.color("muted"))
                                    .child("Tip: Ctrl+P for workspace quick open"),
                            )
                            .child(self.picker_button(
                                "close",
                                "Cancel (Esc)",
                                "cancel",
                                false,
                                cx,
                            )),
                    )
                    .child(
                        div()
                            .px_2()
                            .py_1()
                            .flex()
                            .items_center()
                            .gap_1()
                            .border_b_1()
                            .border_color(self.theme.color("subtle_border"))
                            .child(self.picker_button("back", "Back (Alt+Left)", "back", false, cx))
                            .child(self.picker_button(
                                "chevron-right",
                                "Forward (Alt+Right)",
                                "forward",
                                false,
                                cx,
                            ))
                            .child(self.picker_button(
                                "up",
                                "Parent folder (Alt+Up)",
                                "parent",
                                false,
                                cx,
                            ))
                            .child(self.picker_button("home", "Home", "home", false, cx))
                            .child(self.picker_button(
                                "target",
                                "Project folder",
                                "project",
                                false,
                                cx,
                            ))
                            .child(div().flex_1().min_w_0().px_2().child(location)),
                    )
                    .child(
                        div()
                            .h(px(26.))
                            .flex_shrink_0()
                            .px_3()
                            .flex()
                            .items_center()
                            .gap_1()
                            .bg(self.theme.color("dark_background"))
                            .border_b_1()
                            .border_color(self.theme.color("subtle_border"))
                            .text_xs()
                            .overflow_hidden()
                            .children(breadcrumbs.into_iter().enumerate().map(|(i, (label, path))| {
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_1()
                                    .when(i > 0, |s| {
                                        s.child(
                                            div()
                                                .text_color(self.theme.color("muted"))
                                                .child("/"),
                                        )
                                    })
                                    .child(
                                        div()
                                            .id(("picker-crumb", i))
                                            .px_1()
                                            .rounded(px(3.))
                                            .cursor_pointer()
                                            .text_color(self.theme.color("foreground"))
                                            .hover(|s| s.bg(self.theme.color("selection")))
                                            .child(label)
                                            .on_click(cx.listener(move |s, _, _, cx| {
                                                s.picker_directory(path.clone(), true, cx);
                                                cx.stop_propagation();
                                            })),
                                    )
                            })),
                    )
                    .child(
                        div()
                            .px_3()
                            .py_2()
                            .flex()
                            .items_center()
                            .gap_2()
                            .border_b_1()
                            .border_color(self.theme.color("subtle_border"))
                            .child(
                                self.icon("search")
                                    .size(px(15.))
                                    .text_color(self.theme.color("muted")),
                            )
                            .child(div().flex_1().min_w_0().child(filter))
                            .child(self.picker_button(
                                "code",
                                "Java files only",
                                "java",
                                java_only,
                                cx,
                            ))
                            .child(self.picker_button(
                                "eye",
                                "Show hidden files",
                                "hidden",
                                hidden,
                                cx,
                            )),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_h_0()
                            .flex()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .min_h_0()
                                    .flex()
                                    .flex_col()
                                    .when(count == 0, |panel| {
                                        panel.child(
                                            div()
                                                .p_4()
                                                .text_xs()
                                                .text_color(self.theme.color("muted"))
                                                .child("No matching files"),
                                        )
                                    })
                                    .child(rows),
                            )
                            .child(
                                div()
                                    .w(px(380.))
                                    .flex_shrink_0()
                                    .min_h_0()
                                    .flex()
                                    .flex_col()
                                    .border_l_1()
                                    .border_color(self.theme.color("subtle_border"))
                                    .bg(self.theme.color("dark_background"))
                                    .child(
                                        div()
                                            .h(px(26.))
                                            .flex_shrink_0()
                                            .px_3()
                                            .flex()
                                            .items_center()
                                            .border_b_1()
                                            .border_color(self.theme.color("subtle_border"))
                                            .text_xs()
                                            .text_color(self.theme.color("muted"))
                                            .child(
                                                preview_title
                                                    .unwrap_or_else(|| "Preview".into()),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .id("picker-preview")
                                            .flex_1()
                                            .min_h_0()
                                            .overflow_hidden()
                                            .p_2()
                                            .text_xs()
                                            .when(preview_lines.is_empty(), |p| {
                                                p.child(
                                                    div()
                                                        .p_2()
                                                        .text_color(self.theme.color("muted"))
                                                        .child("Select a file to preview"),
                                                )
                                            })
                                            .children(preview_lines.into_iter().enumerate().map(
                                                |(i, (line, spans))| {
                                                    div()
                                                        .h(px(18.))
                                                        .flex()
                                                        .items_center()
                                                        .gap_2()
                                                        .whitespace_nowrap()
                                                        .overflow_hidden()
                                                        .child(
                                                            div()
                                                                .w(px(24.))
                                                                .flex_shrink_0()
                                                                .text_color(
                                                                    self.theme.color("muted"),
                                                                )
                                                                .child(format!("{:>2}", i + 1)),
                                                        )
                                                        .child(styled_source_line(
                                                            line,
                                                            &spans,
                                                            &self.theme,
                                                        ))
                                                },
                                            )),
                                    ),
                            ),
                    )
                    .when_some(error, |panel, error| {
                        panel.child(
                            div()
                                .px_3()
                                .py_1()
                                .border_t_1()
                                .border_color(self.theme.color("subtle_border"))
                                .text_xs()
                                .text_color(self.theme.color("red"))
                                .child(error),
                        )
                    })
                    .child(
                        div()
                            .h(px(42.))
                            .flex_shrink_0()
                            .px_3()
                            .flex()
                            .items_center()
                            .gap_2()
                            .bg(self.theme.color("dark_background"))
                            .border_t_1()
                            .border_color(self.theme.color("subtle_border"))
                            .child(div().flex_1().min_w_0().text_xs().truncate().child(
                                if selected.is_empty() {
                                    directory
                                } else {
                                    selected
                                },
                            ))
                            .child(
                                div()
                                    .id("picker-open")
                                    .debug_selector(|| "picker-open".into())
                                    .px_3()
                                    .py_1()
                                    .rounded(px(4.))
                                    .cursor_pointer()
                                    .bg(self.theme.color("selection"))
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .text_xs()
                                    .child(self.icon("file").size(px(14.)))
                                    .child("Open")
                                    .on_click(cx.listener(|s, _, window, cx| {
                                        s.accept_file_picker(window, cx);
                                        cx.stop_propagation();
                                    })),
                            ),
                    ),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ::core::prelude::v1::test;

    #[gpui::test]
    fn open_filter_navigate_cancel_and_mouse_select(cx: &mut TestAppContext) {
        let root = std::env::temp_dir().join(format!("jf-file-picker-{}", std::process::id()));
        std::fs::create_dir_all(root.join("nested")).unwrap();
        for name in [
            "Alpha.java",
            "Zeta.java",
            ".Hidden.java",
            "notes.txt",
            "nested/Inside.java",
        ] {
            std::fs::write(root.join(name), "public class Example {}\n").unwrap();
        }
        std::fs::create_dir_all(root.join(".build")).unwrap();
        let targets = ["Alpha", "Zeta"]
            .into_iter()
            .map(|name| {
                (
                    name,
                    serde_json::json!({
                        "classpath": root, "source_path": root, "main_class": name,
                        "open_source": root.join(format!("{name}.java")), "native_method": "main"
                    }),
                )
            })
            .collect::<BTreeMap<_, _>>();
        std::fs::write(
            root.join(".build/targets.json"),
            serde_json::to_string(&targets).unwrap(),
        )
        .unwrap();
        cx.update(|cx| {
            cx.set_global(Theme::load(None));
            input::bindings(cx);
            cx.bind_keys([
                KeyBinding::new("ctrl-o", OpenFile, None),
                KeyBinding::new("enter", SendCommand, None),
                KeyBinding::new("escape", DismissMenu, None),
                KeyBinding::new("f5", Continue, None),
            ]);
        });
        let (view, cx) = cx.add_window_view(|window, cx| {
            let mut s = Debugger::new(cx);
            s.layout_path = None;
            s.source_path = root.join("Alpha.java").to_string_lossy().into_owned();
            window.focus(&s.focus);
            s
        });
        cx.run_until_parked();
        cx.simulate_keystrokes("ctrl-o");
        cx.run_until_parked();
        assert!(cx.debug_bounds("file-picker-dialog").is_some());
        view.update(cx, |s, _| {
            assert_eq!(
                s.file_picker
                    .as_ref()
                    .unwrap()
                    .visible
                    .iter()
                    .map(|e| e.name.as_str())
                    .collect::<Vec<_>>(),
                ["nested", "Alpha.java", "Zeta.java"]
            );
        });
        cx.simulate_keystrokes("f5");
        view.update(cx, |s, _| {
            assert!(
                s.session.is_none() && s.native.session.is_none(),
                "Modal let F5 launch behind it"
            )
        });
        cx.simulate_keystrokes("down");
        view.update(cx, |s, _| {
            assert_eq!(s.file_picker.as_ref().unwrap().selected, 1)
        });
        cx.simulate_keystrokes("up");
        view.update(cx, |s, _| {
            assert_eq!(s.file_picker.as_ref().unwrap().selected, 0)
        });
        cx.simulate_input("zEt");
        cx.run_until_parked();
        view.update(cx, |s, _| {
            assert_eq!(s.file_picker.as_ref().unwrap().visible[0].name, "Zeta.java")
        });
        cx.simulate_keystrokes("enter");
        cx.run_until_parked();
        view.update(cx, |s, cx| {
            assert!(s.file_picker.is_none());
            assert!(s.source_path.ends_with("Zeta.java"));
            assert_eq!(
                s.value(2, cx),
                "Zeta",
                "Picking an example did not switch launch settings"
            );
        });

        cx.simulate_keystrokes("ctrl-o");
        cx.run_until_parked();
        cx.simulate_input("missing");
        cx.run_until_parked();
        cx.simulate_keystrokes("enter escape");
        cx.run_until_parked();
        view.update(cx, |s, _| {
            assert!(s.file_picker.is_none());
            assert!(s.source_path.ends_with("Zeta.java"));
        });

        cx.simulate_keystrokes("ctrl-o");
        cx.run_until_parked();
        cx.simulate_keystrokes("ctrl-l ctrl-a");
        cx.simulate_input(&root.join("nested").to_string_lossy());
        cx.simulate_keystrokes("enter");
        cx.run_until_parked();
        view.update(cx, |s, _| {
            assert!(
                s.file_picker
                    .as_ref()
                    .unwrap()
                    .directory
                    .ends_with("nested")
            )
        });
        cx.simulate_keystrokes("alt-up");
        cx.run_until_parked();
        view.update(cx, |s, _| {
            assert_eq!(s.file_picker.as_ref().unwrap().directory, root)
        });
        cx.simulate_keystrokes("alt-left");
        cx.run_until_parked();
        view.update(cx, |s, _| {
            assert!(
                s.file_picker
                    .as_ref()
                    .unwrap()
                    .directory
                    .ends_with("nested")
            )
        });
        cx.simulate_keystrokes("ctrl-l ctrl-a");
        cx.simulate_input(&root.join("missing-folder").to_string_lossy());
        cx.simulate_keystrokes("enter");
        cx.run_until_parked();
        view.update(cx, |s, _| {
            assert!(s.file_picker.as_ref().unwrap().error.is_some());
            assert!(s.source_path.ends_with("Zeta.java"));
        });
        cx.simulate_keystrokes("escape ctrl-o");
        cx.run_until_parked();
        // Click a row while the location field is focused, then the Open button.
        cx.simulate_keystrokes("ctrl-l");
        let row = cx.debug_bounds("picker-row-1").unwrap().center();
        cx.simulate_mouse_down(row, MouseButton::Left, Modifiers::default());
        cx.simulate_mouse_up(row, MouseButton::Left, Modifiers::default());
        cx.run_until_parked();
        let open = cx.debug_bounds("picker-open").unwrap().center();
        cx.simulate_mouse_down(open, MouseButton::Left, Modifiers::default());
        cx.simulate_mouse_up(open, MouseButton::Left, Modifiers::default());
        cx.run_until_parked();
        view.update(cx, |s, cx| {
            assert!(s.file_picker.is_none());
            assert!(s.source_path.ends_with("Alpha.java"));
            assert_eq!(s.value(2, cx), "Alpha");
        });
        std::fs::remove_dir_all(root).unwrap();
    }
}

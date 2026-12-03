mod backend;
mod disasm;
mod dock;
mod dock_ui;
mod example_targets;
mod file_picker;
mod fuzzy;
mod history;
mod inspection;
mod jdk;
use disasm::{Listing, Location};
mod motion;
mod native;
mod quick_open;
mod rad_chrome;
mod session_state;
mod zoom;
use motion::Tween;
mod icons;
mod smoke;
mod theme;
mod ui;
mod visualizer;
use theme::Theme;
mod input;
use backend::{Reply, Session};
use gpui::{div, prelude::*, px, *};

use input::TextInput;
use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    sync::{Arc, mpsc},
    time::Duration,
};
actions!(
    jf,
    [
        Continue,
        StepOver,
        StepBack,
        StepInto,
        StepOut,
        StepOutLoop,
        StepInstruction,
        Pause,
        SendCommand,
        DismissMenu,
        ZoomIn,
        ZoomOut,
        ResetZoom,
        NativeLine,
        NativeReturn,
        NativeRunTo,
        OpenFile,
        QuickOpenFile,
        CloseSourceTab,
        NextSourceTab,
        PrevSourceTab,
        NavBack,
        NavForward,
        FindInFile,
        FindNext,
        FindPrev,
        GoToLine,
        ConsoleHistoryPrev,
        ConsoleHistoryNext
    ]
);
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum LaunchMode {
    Auto,
    Java,
    Native,
}
#[derive(Clone)]
pub(crate) struct SourceBuffer {
    pub path: String,
    pub canonical_path: Option<std::path::PathBuf>,
    pub class: String,
    pub source: String,
    pub lines: Arc<Vec<SharedString>>,
    pub highlights: Arc<Vec<Vec<(std::ops::Range<usize>, &'static str)>>>,
    pub scroll_y: f32,
}
struct Debugger {
    native: native::View,
    native_motion: Option<Tween>,
    native_scroll_motion: Option<Tween>,
    launch_mode: LaunchMode,
    text_zoom: f32,
    tab_scrolls: BTreeMap<u64, ScrollHandle>,
    tab_headers: BTreeMap<u64, (Vec<dock::Tab>, dock::Tab, u32)>,
    layout: dock::Layout,
    layout_path: Option<std::path::PathBuf>,
    session_path: Option<std::path::PathBuf>,
    dragging_tab: bool,
    focused_dock: u64,
    split_drag: Option<(u64, dock::Axis, dock_ui::Rect)>,
    disasm_width: f32,
    listing: Listing,
    current_location: Option<Location>,
    bytecode_row: Option<usize>,
    bytecode_scroll: UniformListScrollHandle,
    bytecode_motion: Option<Tween>,
    bytecode_scroll_motion: Option<Tween>,
    source_root: String,
    disasm_fraction: f32,
    wanted_disasm_class: String,
    disasm_class: String,
    disasm_classpath: String,
    disasm_cache: BTreeMap<String, String>,
    pending_disasm: BTreeSet<String>,
    menu: Option<&'static str>,
    right_top_fraction: f32,
    right_bottom_fraction: f32,
    editor_width: f32,
    focused_pane: &'static str,
    execution_motion: Option<Tween>,
    scroll_motion: Option<Tween>,
    line_trail: Option<(usize, std::time::Instant)>,
    value_changes: BTreeMap<String, std::time::Instant>,
    inspector_tab: String,
    bottom_tab: String,
    sidebar_width: f32,
    path_open: bool,
    file_picker: Option<file_picker::Picker>,
    quick_open: Option<quick_open::QuickOpen>,
    open_files: Vec<SourceBuffer>,
    active_file: usize,
    nav_history: Vec<String>,
    nav_index: usize,
    file_tabs_scroll: ScrollHandle,
    selected_frame: usize,
    pause_generation: usize,
    console_open: bool,
    console_scroll: UniformListScrollHandle,
    console_history: Vec<String>,
    console_history_index: Option<usize>,
    output_unread: bool,
    search_open: bool,
    search_input: Entity<TextInput>,
    search_matches: Vec<usize>,
    search_cursor: usize,
    _search_subscription: Subscription,
    goto_open: bool,
    goto_input: Entity<TextInput>,
    inspection_scroll: UniformListScrollHandle,
    step_started: Option<std::time::Instant>,
    launch_generation: u64,
    source_lines: Arc<Vec<SharedString>>,
    source_highlights: Arc<Vec<Vec<(std::ops::Range<usize>, &'static str)>>>,
    bytecode_lines: Vec<SharedString>,
    editor_scroll: UniformListScrollHandle,
    focus: FocusHandle,
    theme: Theme,
    theme_checked: std::time::Instant,
    theme_loading: bool,
    breakpoints: BTreeSet<String>,
    confirmed: BTreeSet<String>,
    source: String,
    source_class: String,
    source_path: String,
    current_line: Option<usize>,
    status: String,
    setup: bool,
    fields: Vec<Entity<TextInput>>,
    session: Option<Session>,
    log: String,
    log_lines: VecDeque<SharedString>,
    panels: BTreeMap<String, String>,
    tab: String,
    watches: Vec<String>,
    inspection: inspection::State,
    visualizer: visualizer::State,
    history: history::History,
    attached_session: bool,
    temp_relaunch_bp: Option<String>,
    java_thread: String,
    java_stack: Vec<backend::Frame>,
    java_threads: Vec<backend::JavaThread>,
    extra_tx: mpsc::Sender<Reply>,
    extra_rx: mpsc::Receiver<Reply>,
}
impl Debugger {
    #[cfg(test)]
    fn new(cx: &mut Context<Self>) -> Self {
        Self::new_with_cli(session_state::CliArgs::default(), cx)
    }
    fn new_with_cli(cli: session_state::CliArgs, cx: &mut Context<Self>) -> Self {
        let (extra_tx, extra_rx) = mpsc::channel();
        let is_smoke = cli.is_smoke_test() || cfg!(test);
        let layout_path = if is_smoke {
            None
        } else {
            Some(std::path::PathBuf::from(".jf/layout.json"))
        };
        let session_path = if is_smoke {
            None
        } else {
            Some(session_state::SavedSession::default_path())
        };
        let (layout, layout_warning) = match layout_path
            .as_ref()
            .map(|p| dock::Layout::load(p))
            .transpose()
        {
            Ok(l) => (l.unwrap_or_default(), None),
            Err(e) => (dock::Layout::default(), Some(e)),
        };
        cx.spawn(async move |this, cx| {
            loop {
                let sleep_ms = this
                    .update(cx, |this, cx| {
                        let changed = this.poll();
                        if !this.value_changes.is_empty() {
                            let now = std::time::Instant::now();
                            this.value_changes.retain(|_, start| {
                                now.duration_since(*start) < Duration::from_millis(650)
                            });
                        }
                        if !this.theme_loading
                            && this.theme_checked.elapsed() > Duration::from_secs(2)
                        {
                            this.theme_loading = true;
                            this.theme_checked = std::time::Instant::now();
                            let prev = this.theme.clone();
                            let bg = cx.background_executor().clone();
                            cx.spawn(async move |this, cx| {
                                let loaded = bg.spawn(async move { Theme::load(Some(&prev)) }).await;
                                let _ = this.update(cx, |this, cx| {
                                    this.theme_loading = false;
                                    if loaded != this.theme {
                                        this.theme = loaded.clone();
                                        cx.set_global(loaded);
                                        for f in &this.fields {
                                            f.update(cx, |_, cx| cx.notify());
                                        }
                                        cx.notify();
                                    }
                                });
                            })
                            .detach();
                        }
                        if changed {
                            cx.notify();
                        }
                        if this.step_started.is_some() || this.native.pending_step {
                            4
                        } else if this.session.is_some()
                            || this.native.session.is_some()
                            || !this.pending_disasm.is_empty()
                        {
                            16
                        } else {
                            200
                        }
                    })
                    .unwrap_or(0);
                if sleep_ms == 0 {
                    break;
                }
                cx.background_executor()
                    .timer(Duration::from_millis(sleep_ms))
                    .await;
            }
        })
        .detach();
        let mut initial_path = "examples/Demo.java".to_string();
        let mut initial_source = include_str!("../examples/Demo.java").to_string();
        let mut initial_class = "Demo".to_string();
        let mut initial_classpath = "examples".to_string();
        let mut initial_source_root = "examples".to_string();
        let mut initial_main_class = "Demo".to_string();
        let mut initial_program_args = String::new();
        let mut initial_native_method = "main".to_string();
        let mut initial_launch_mode = LaunchMode::Auto;
        let mut startup_note: Option<String> = None;
        let cli_specified = cli.file_or_class.is_some()
            || cli.classpath.is_some()
            || cli.source_path.is_some()
            || !cli.program_args.is_empty();

        if !is_smoke {
            if let Some(arg) = cli.file_or_class.as_deref() {
                let arg_path = std::path::Path::new(arg);
                if arg_path.is_file() {
                    match std::fs::read_to_string(arg_path) {
                        Ok(src) => {
                            let canonical = arg_path
                                .canonicalize()
                                .unwrap_or_else(|_| arg_path.to_path_buf());
                            let path_str = canonical.to_string_lossy().into_owned();
                            let inferred =
                                session_state::infer_target_for_source(&canonical, &src);
                            initial_class = source_class(&path_str, &src);
                            initial_path = path_str;
                            initial_source = src;
                            if let Ok(target) = inferred {
                                initial_classpath = target.classpath;
                                initial_source_root = target.source_path;
                                initial_main_class = target.main_class;
                                initial_native_method = target.native_method;
                            } else {
                                initial_main_class = initial_class.clone();
                            }
                        }
                        Err(e) => {
                            startup_note = Some(format!("Cannot open {arg}: {e}"));
                        }
                    }
                } else {
                    initial_main_class = arg.to_owned();
                    initial_classpath = cli.classpath.clone().unwrap_or_else(|| ".".into());
                    initial_source_root = cli
                        .source_path
                        .clone()
                        .unwrap_or_else(|| initial_classpath.clone());
                    let rel = format!("{}.java", arg.replace('.', "/"));
                    for dir in std::env::split_paths(&initial_source_root)
                        .chain(std::env::split_paths(&initial_classpath))
                    {
                        let candidate = dir.join(&rel);
                        if let Ok(src) = std::fs::read_to_string(&candidate) {
                            let canonical = candidate.canonicalize().unwrap_or(candidate);
                            let path_str = canonical.to_string_lossy().into_owned();
                            initial_class = source_class(&path_str, &src);
                            initial_path = path_str;
                            initial_source = src;
                            break;
                        }
                    }
                }
            } else if let Some(saved) = session_path
                .as_ref()
                .and_then(|p| session_state::SavedSession::load(p))
            {
                let saved_path = std::path::Path::new(&saved.last_file);
                if !saved.last_file.is_empty() && saved_path.is_file() {
                    if let Ok(src) = std::fs::read_to_string(saved_path) {
                        initial_class = source_class(&saved.last_file, &src);
                        initial_path = saved.last_file.clone();
                        initial_source = src;
                        let inferred =
                            session_state::infer_target_for_source(saved_path, &initial_source)
                                .ok();
                        initial_classpath = if !saved.classpath.is_empty() {
                            saved.classpath
                        } else {
                            inferred
                                .as_ref()
                                .map(|t| t.classpath.clone())
                                .unwrap_or_else(|| ".".into())
                        };
                        initial_source_root = if !saved.source_path.is_empty() {
                            saved.source_path
                        } else {
                            inferred
                                .as_ref()
                                .map(|t| t.source_path.clone())
                                .unwrap_or_else(|| initial_classpath.clone())
                        };
                        initial_main_class = if !saved.main_class.is_empty() {
                            saved.main_class
                        } else {
                            inferred
                                .as_ref()
                                .map(|t| t.main_class.clone())
                                .unwrap_or_else(|| initial_class.clone())
                        };
                        initial_program_args = saved.program_args;
                        if !saved.native_method.is_empty() {
                            initial_native_method = saved.native_method;
                        }
                        initial_launch_mode = match saved.launch_mode.as_str() {
                            "java" => LaunchMode::Java,
                            "native" => LaunchMode::Native,
                            _ => LaunchMode::Auto,
                        };
                    }
                }
            }

            if let Some(cp) = cli.classpath {
                initial_classpath = cp;
            }
            if let Some(sp) = cli.source_path {
                initial_source_root = sp;
            }
            if !cli.program_args.is_empty() {
                initial_program_args = session_state::join_program_args(&cli.program_args);
            }
        }

        let (source_lines, source_highlights) = tokenize_java_source(&initial_source);
        let source_lines = Arc::new(source_lines);
        let source_highlights = Arc::new(source_highlights);
        let initial_buffer = SourceBuffer {
            canonical_path: std::path::Path::new(&initial_path).canonicalize().ok(),
            path: initial_path.clone(),
            class: initial_class.clone(),
            source: initial_source.clone(),
            lines: source_lines.clone(),
            highlights: source_highlights.clone(),
            scroll_y: 0.,
        };
        let search_input = cx.new(|cx| TextInput::new("", cx).with_placeholder("Find in file…"));
        let _search_subscription = cx.observe(&search_input, |s, _, cx| {
            s.update_search_matches(cx);
            cx.notify();
        });
        let goto_input = cx.new(|cx| TextInput::new("", cx).with_placeholder("Line number…"));
        let initial_log = "Welcome to jf. Open any .java file and press F5 to auto-compile with javac -g and debug.\n";
        let mut debugger = Self {
            native: native::View::default(),
            native_motion: None,
            native_scroll_motion: None,
            launch_mode: initial_launch_mode,
            text_zoom: 1.,
            tab_scrolls: BTreeMap::new(),
            tab_headers: BTreeMap::new(),
            layout,
            layout_path,
            session_path,
            dragging_tab: false,
            focused_dock: 3,
            split_drag: None,
            disasm_width: 900.,
            listing: Listing::default(),
            current_location: None,
            bytecode_row: None,
            bytecode_scroll: UniformListScrollHandle::new(),
            bytecode_motion: None,
            bytecode_scroll_motion: None,
            source_root: initial_source_root.clone(),
            disasm_fraction: 0.36,
            wanted_disasm_class: initial_main_class.clone(),
            disasm_class: String::new(),
            disasm_classpath: initial_classpath.clone(),
            disasm_cache: BTreeMap::new(),
            pending_disasm: BTreeSet::new(),
            menu: None,
            right_top_fraction: 0.25,
            right_bottom_fraction: 0.25,
            editor_width: 900.,
            focused_pane: "editor",
            execution_motion: None,
            scroll_motion: None,
            line_trail: None,
            value_changes: BTreeMap::new(),
            inspector_tab: "Watch".into(),
            bottom_tab: "Call Stack".into(),
            sidebar_width: 390.,
            path_open: false,
            file_picker: None,
            quick_open: None,
            open_files: vec![initial_buffer],
            active_file: 0,
            nav_history: vec![initial_path.clone()],
            nav_index: 0,
            file_tabs_scroll: ScrollHandle::new(),
            selected_frame: 1,
            pause_generation: 0,
            console_open: true,
            console_scroll: UniformListScrollHandle::new(),
            console_history: Vec::new(),
            console_history_index: None,
            output_unread: false,
            search_open: false,
            search_input,
            search_matches: Vec::new(),
            search_cursor: 0,
            _search_subscription,
            goto_open: false,
            goto_input,
            inspection_scroll: UniformListScrollHandle::new(),
            step_started: None,
            launch_generation: 0,
            source_lines,
            source_highlights,
            bytecode_lines: vec!["Click Disassemble to inspect JVM bytecode.".into()],
            editor_scroll: UniformListScrollHandle::new(),
            focus: cx.focus_handle(),
            theme: cx.global::<Theme>().clone(),
            theme_checked: std::time::Instant::now(),
            theme_loading: false,
            breakpoints: BTreeSet::new(),
            confirmed: BTreeSet::new(),
            source: initial_source,
            source_class: initial_class,
            source_path: initial_path.clone(),
            current_line: None,
            status: format!("{initial_main_class} ready"),
            setup: false,
            fields: vec![
                cx.new(|cx| TextInput::new(&initial_classpath, cx).with_placeholder("Classpath…")),
                cx.new(|cx| TextInput::new(&initial_source_root, cx).with_placeholder("Source root…")),
                cx.new(|cx| TextInput::new(&initial_main_class, cx).with_placeholder("Main class or host:port")),
                cx.new(|cx| TextInput::new(&format!("{initial_main_class}:8"), cx)),
                cx.new(|cx| TextInput::new("counter", cx)),
                cx.new(|cx| TextInput::new("help", cx)),
                cx.new(|cx| TextInput::new(&initial_path, cx)),
                cx.new(|cx| TextInput::new(&initial_native_method, cx)),
                cx.new(|cx| {
                    TextInput::new(&initial_program_args, cx)
                        .with_placeholder("Program args (e.g. --flag \"value\")")
                }),
            ],
            session: None,
            log: initial_log.into(),
            log_lines: initial_log.lines().map(|l| SharedString::from(l.to_owned())).collect(),
            panels: BTreeMap::new(),
            tab: "Source".into(),
            watches: vec![],
            inspection: inspection::State::default(),
            visualizer: visualizer::State::default(),
            history: history::History::default(),
            attached_session: false,
            temp_relaunch_bp: None,
            java_thread: "main".into(),
            java_stack: vec![],
            java_threads: vec![],
            extra_tx,
            extra_rx,
        };
        if let Some(e) = layout_warning {
            debugger.append_log(&format!("\nCannot restore layout: {e}\n"));
        }
        if let Some(note) = startup_note {
            debugger.append_log(&format!("\n{note}\n"));
            debugger.status = note;
        }
        if cli_specified {
            debugger.persist_session(cx);
        }
        debugger.request_disassembly(&initial_main_class);
        debugger
    }
    fn save_active_scroll(&mut self) {
        if let Some(buf) = self.open_files.get_mut(self.active_file) {
            let handle = self.editor_scroll.0.borrow().base_handle.clone();
            buf.scroll_y = f32::from(handle.offset().y);
        }
    }
    fn restore_active_scroll(&self) {
        if let Some(buf) = self.open_files.get(self.active_file) {
            let handle = self.editor_scroll.0.borrow().base_handle.clone();
            let mut offset = handle.offset();
            offset.y = px(buf.scroll_y);
            handle.set_offset(offset);
        }
    }
    fn record_nav(&mut self, path: &str) {
        if self.nav_history.get(self.nav_index).map(String::as_str) == Some(path) {
            return;
        }
        if !self.nav_history.is_empty() && self.nav_index + 1 < self.nav_history.len() {
            self.nav_history.truncate(self.nav_index + 1);
        }
        self.nav_history.push(path.to_owned());
        if self.nav_history.len() > 64 {
            self.nav_history.remove(0);
        }
        self.nav_index = self.nav_history.len().saturating_sub(1);
    }
    fn find_open_file(&self, path: &str) -> Option<usize> {
        if let Some(pos) = self.open_files.iter().position(|b| b.path == path) {
            return Some(pos);
        }
        let target_canon = std::path::Path::new(path).canonicalize().ok()?;
        self.open_files
            .iter()
            .position(|b| b.canonical_path.as_ref() == Some(&target_canon))
    }
    pub(crate) fn open_or_activate_buffer(
        &mut self,
        path: String,
        class: String,
        source: String,
        record_nav: bool,
    ) {
        self.save_active_scroll();
        if let Some(idx) = self.find_open_file(&path) {
            self.active_file = idx;
            let unchanged = self.open_files[idx].source == source;
            let (lines, highlights) = if unchanged {
                (
                    self.open_files[idx].lines.clone(),
                    self.open_files[idx].highlights.clone(),
                )
            } else {
                let (l, h) = tokenize_java_source(&source);
                (Arc::new(l), Arc::new(h))
            };
            let buf = &mut self.open_files[idx];
            if !unchanged {
                buf.path = path.clone();
                buf.class = class.clone();
                buf.source = source.clone();
                buf.lines = lines.clone();
                buf.highlights = highlights.clone();
            }
            self.source_path = buf.path.clone();
            self.source_class = buf.class.clone();
            self.source = buf.source.clone();
            self.source_lines = lines;
            self.source_highlights = highlights;
            self.search_matches.clear();
            self.search_cursor = 0;
            self.restore_active_scroll();
        } else {
            let (l, h) = tokenize_java_source(&source);
            let lines = Arc::new(l);
            let highlights = Arc::new(h);
            let canonical_path = std::path::Path::new(&path).canonicalize().ok();
            self.open_files.push(SourceBuffer {
                path: path.clone(),
                canonical_path,
                class: class.clone(),
                source: source.clone(),
                lines: lines.clone(),
                highlights: highlights.clone(),
                scroll_y: 0.,
            });
            self.active_file = self.open_files.len() - 1;
            self.source_path = path.clone();
            self.source_class = class;
            self.source = source;
            self.source_lines = lines;
            self.source_highlights = highlights;
            self.search_matches.clear();
            self.search_cursor = 0;
            self.restore_active_scroll();
        }
        self.file_tabs_scroll.scroll_to_item(self.active_file);
        if record_nav {
            self.record_nav(&path);
        }
    }
    pub(crate) fn persist_session(&self, cx: &App) {
        let Some(path) = &self.session_path else {
            return;
        };
        let last_file = std::path::Path::new(&self.source_path)
            .canonicalize()
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_else(|_| self.source_path.clone());
        let saved = session_state::SavedSession {
            last_file,
            classpath: self.value(0, cx),
            source_path: self.value(1, cx),
            main_class: self.value(2, cx),
            program_args: self.value(8, cx),
            native_method: self.value(7, cx),
            launch_mode: match self.launch_mode {
                LaunchMode::Java => "java",
                LaunchMode::Native => "native",
                LaunchMode::Auto => "auto",
            }
            .into(),
        };
        let _ = saved.save(path);
    }
    pub(crate) fn compile_target_if_needed(
        &mut self,
        classpath: &str,
        source_path: &str,
        main_class: &str,
        minimum_jdk: u32,
    ) -> bool {
        let active =
            (!self.source_path.is_empty()).then(|| std::path::Path::new(&self.source_path));
        match session_state::ensure_compiled(
            classpath,
            source_path,
            main_class,
            active,
            minimum_jdk,
        ) {
            Ok(session_state::CompileOutcome::Compiled {
                source,
                out_dir,
                jdk_version,
            }) => {
                self.append_log(&format!(
                    "\nCompiled {} with javac -g (Java {jdk_version}) → {}\n",
                    source.display(),
                    out_dir.display()
                ));
                self.disasm_cache.remove(main_class);
                self.disasm_class.clear();
                true
            }
            Ok(session_state::CompileOutcome::UpToDate | session_state::CompileOutcome::Skipped) => {
                true
            }
            Err(error) => {
                self.output_unread = true;
                self.status = "Compilation failed (see Output)".into();
                self.append_log(&format!("\n{error}\n"));
                false
            }
        }
    }
    pub(crate) fn sync_target_for_active_source(
        &mut self,
        clear_other_bps: bool,
        force: bool,
        cx: &mut App,
    ) {
        if self.session.is_some() || self.native.session.is_some() {
            return;
        }
        let path = std::path::Path::new(&self.source_path);
        let is_example = example_targets::for_source(path).ok().flatten().is_some();
        let target = match session_state::infer_target_for_source(path, &self.source) {
            Ok(target) => target,
            Err(error) => {
                self.status = error;
                return;
            }
        };
        let current_main = self.value(2, cx);
        let current_cp = self.value(0, cx);
        let should_update = force
            || is_example
            || session_state::source_has_main(&self.source)
            || current_main.is_empty()
            || current_main == "Demo"
            || current_cp != target.classpath;
        if !should_update {
            self.persist_session(cx);
            return;
        }
        let changed = current_main != target.main_class || current_cp != target.classpath;
        if !changed && !force {
            self.persist_session(cx);
            return;
        }
        if clear_other_bps {
            let prefix = format!("{}:", target.main_class);
            self.breakpoints.retain(|bp| bp.starts_with(&prefix));
        }
        self.confirmed.clear();
        self.watches.clear();
        self.panels.clear();
        self.inspection = inspection::State::default();
        self.native = native::View::default();
        self.fields[0] =
            cx.new(|cx| TextInput::new(&target.classpath, cx).with_placeholder("Classpath…"));
        self.fields[1] =
            cx.new(|cx| TextInput::new(&target.source_path, cx).with_placeholder("Source root…"));
        self.fields[2] = cx.new(|cx| {
            TextInput::new(&target.main_class, cx).with_placeholder("Main class or host:port")
        });
        self.fields[7] = cx.new(|cx| TextInput::new(&target.native_method, cx));
        self.source_root = target.source_path;
        self.disasm_classpath = target.classpath;
        self.disasm_cache.clear();
        self.pending_disasm.clear();
        self.disasm_class.clear();
        self.listing = Listing::default();
        self.current_line = None;
        self.current_location = None;
        self.bytecode_row = None;
        self.request_disassembly(&target.main_class);
        self.status = format!("{} ready", target.main_class);
        self.persist_session(cx);
    }
    pub(crate) fn switch_source_tab(&mut self, index: usize, record_nav: bool, cx: &mut App) {
        if index >= self.open_files.len() || index == self.active_file {
            return;
        }
        self.save_active_scroll();
        self.active_file = index;
        let buf = self.open_files[index].clone();
        self.source_path = buf.path.clone();
        self.source_class = buf.class;
        self.source = buf.source;
        self.source_lines = buf.lines;
        self.source_highlights = buf.highlights;
        self.search_matches.clear();
        self.search_cursor = 0;
        self.scroll_motion = None;
        self.execution_motion = None;
        self.restore_active_scroll();
        self.file_tabs_scroll.scroll_to_item(self.active_file);
        if record_nav {
            self.record_nav(&buf.path);
        }
        self.sync_target_for_active_source(false, false, cx);
    }
    pub(crate) fn close_source_tab(&mut self, index: usize, cx: &mut App) {
        if self.open_files.len() <= 1 || index >= self.open_files.len() {
            return;
        }
        self.save_active_scroll();
        self.open_files.remove(index);
        if self.active_file >= self.open_files.len() {
            self.active_file = self.open_files.len() - 1;
        } else if index < self.active_file {
            self.active_file -= 1;
        }
        let buf = self.open_files[self.active_file].clone();
        self.source_path = buf.path;
        self.source_class = buf.class;
        self.source = buf.source;
        self.source_lines = buf.lines;
        self.source_highlights = buf.highlights;
        self.search_matches.clear();
        self.search_cursor = 0;
        self.scroll_motion = None;
        self.restore_active_scroll();
        self.sync_target_for_active_source(false, false, cx);
    }
    pub(crate) fn nav_back(&mut self, cx: &mut App) {
        if self.nav_index == 0 || self.nav_history.is_empty() {
            return;
        }
        self.nav_index -= 1;
        let path = self.nav_history[self.nav_index].clone();
        self.navigate_to_history_path(&path, cx);
    }
    pub(crate) fn nav_forward(&mut self, cx: &mut App) {
        if self.nav_index + 1 >= self.nav_history.len() {
            return;
        }
        self.nav_index += 1;
        let path = self.nav_history[self.nav_index].clone();
        self.navigate_to_history_path(&path, cx);
    }
    fn navigate_to_history_path(&mut self, path: &str, cx: &mut App) {
        if let Some(idx) = self.find_open_file(path) {
            self.switch_source_tab(idx, false, cx);
        } else if let Ok(source) = std::fs::read_to_string(path) {
            let class = source_class(path, &source);
            self.open_or_activate_buffer(path.to_owned(), class, source, false);
            self.sync_target_for_active_source(false, false, cx);
        }
    }
    pub(crate) fn open_source_path(&mut self, path: &str, cx: &mut App) {
        self.fields[6] = cx.new(|cx| TextInput::new(path, cx));
        self.open_source(cx);
    }
    pub(crate) fn append_log(&mut self, text: &str) {
        if text.is_empty() {
            return;
        }
        let had_trailing_newline = self.log.is_empty() || self.log.ends_with('\n');
        self.log.push_str(text);
        if self.log.len() > 200_000 {
            let mut offset = self.log.len() - 150_000;
            while !self.log.is_char_boundary(offset) {
                offset += 1;
            }
            self.log.drain(..offset);
        }
        let mut pieces = text.split('\n').peekable();
        if !had_trailing_newline {
            if let Some(first) = pieces.next() {
                if let Some(last) = self.log_lines.back_mut() {
                    let mut combined = String::with_capacity(last.len() + first.len());
                    combined.push_str(last.as_ref());
                    combined.push_str(first.trim_end_matches('\r'));
                    *last = SharedString::from(combined);
                } else {
                    self.log_lines
                        .push_back(SharedString::from(first.trim_end_matches('\r').to_owned()));
                }
            }
        }
        while let Some(part) = pieces.next() {
            if part.is_empty() && pieces.peek().is_none() {
                break;
            }
            self.log_lines
                .push_back(SharedString::from(part.trim_end_matches('\r').to_owned()));
        }
        while self.log_lines.len() > 500 {
            self.log_lines.pop_front();
        }
        if let Some(last) = self.log_lines.len().checked_sub(1) {
            self.console_scroll
                .scroll_to_item(last, ScrollStrategy::Bottom);
        }
    }
    pub(crate) fn effective_launch_is_java(&self) -> bool {
        match self.launch_mode {
            LaunchMode::Java => true,
            LaunchMode::Native => false,
            LaunchMode::Auto => self.session.is_some() || !self.breakpoints.is_empty(),
        }
    }
    pub(crate) fn update_search_matches(&mut self, cx: &App) {
        let query = self.search_input.read(cx).content.to_lowercase();
        self.search_matches.clear();
        self.search_cursor = 0;
        if query.is_empty() {
            return;
        }
        for (i, line) in self.source_lines.iter().enumerate() {
            if line.to_lowercase().contains(&query) {
                self.search_matches.push(i + 1);
            }
        }
        if let Some(&line) = self.search_matches.first() {
            self.jump_to_source_line(line);
        }
    }
    pub(crate) fn jump_to_source_line(&mut self, line: usize) {
        if self.source_lines.is_empty() {
            return;
        }
        let line = line.clamp(1, self.source_lines.len());
        self.scroll_motion = None;
        self.editor_scroll
            .scroll_to_item(line.saturating_sub(1), ScrollStrategy::Center);
    }
    pub(crate) fn step_search(&mut self, forward: bool) {
        if self.search_matches.is_empty() {
            return;
        }
        if forward {
            self.search_cursor = (self.search_cursor + 1) % self.search_matches.len();
        } else {
            self.search_cursor = if self.search_cursor == 0 {
                self.search_matches.len() - 1
            } else {
                self.search_cursor - 1
            };
        }
        let line = self.search_matches[self.search_cursor];
        self.jump_to_source_line(line);
    }
    fn value(&self, i: usize, cx: &App) -> String {
        self.fields[i].read(cx).content.to_string()
    }
    fn send(&mut self, cmd: &str) {
        if frame_command(cmd)
            || ["run", "cont", "next", "step", "step up", "stepi", "step out-loop"].contains(&cmd)
            || cmd.starts_with("until ")
        {
            self.inspection.invalidate();
            self.visualizer.invalidate();
        }
        if let Some(s) = &self.session {
            s.send(cmd);
            self.append_log(&format!("\n› {cmd}\n"));
        } else {
            self.append_log("\nStart a session first.\n");
        }
    }
    fn inspect(&self, cmd: &str) {
        if let Some(s) = &self.session {
            s.inspect(cmd);
        }
    }
    fn refresh(&mut self) {
        self.inspect("wherei");
        self.inspect("threads");
        self.inspect("stop");
    }
    fn poll(&mut self) -> bool {
        let mut replies = vec![];
        if let Some(s) = &self.session {
            while let Ok(r) = s.rx.try_recv() {
                replies.push(r);
            }
        }
        while let Ok(r) = self.extra_rx.try_recv() {
            replies.push(r);
        }
        let changed = self.poll_native() || !replies.is_empty();
        for r in replies {
            if r.command == "@visualize" {
                match serde_json::from_str::<visualizer::VizResponse>(&r.text) {
                    Ok(response) => {
                        let response_epoch = response.epoch;
                        self.visualizer.apply(response);
                        self.sync_live_history_visualizer();
                        if response_epoch == self.inspection.epoch {
                            self.request_visualize_inactive_next();
                        }
                    }
                    Err(error) => {
                        self.status = format!("Invalid visualizer response: {error}");
                    }
                }
                continue;
            }
            if r.command == "@inspect" {
                match serde_json::from_str::<inspection::Response>(&r.text) {
                    Ok(response) => {
                        let snapshot =
                            response.kind == "snapshot" && response.epoch == self.inspection.epoch;
                        let requests = self.inspection.apply(response);
                        if snapshot {
                            self.panels.insert(
                                "locals".into(),
                                self.inspection
                                    .locals
                                    .iter()
                                    .map(|node| format!("{} = {}", node.name, node.summary))
                                    .collect::<Vec<_>>()
                                    .join("\n"),
                            );
                            for id in &self.inspection.changed {
                                if let Some(name) = id.strip_prefix("local:") {
                                    self.value_changes
                                        .insert(name.into(), std::time::Instant::now());
                                }
                            }
                            self.visualizer.on_new_epoch(self.inspection.epoch);
                            if self.layout.root.is_visible(dock::Tab::Visualizer) {
                                self.request_visualize_active();
                            }
                        }
                        self.sync_live_history_inspection();
                        for id in requests {
                            self.request_value_children(&id, 0);
                        }
                    }
                    Err(error) => {
                        self.inspection.error = Some(format!("Invalid inspector response: {error}"))
                    }
                }
                continue;
            }
            if r.command == "@state" {
                match serde_json::from_str::<backend::State>(&r.text) {
                    Ok(state) => self.apply_java_state(state),
                    Err(error) => self.append_log(&format!("Invalid JDI state: {error}\n")),
                }
                continue;
            }
            if r.command == "stream" {
                self.append_log(&r.text);
                continue;
            }
            if let Some(tag) = r.command.strip_prefix("javap:") {
                let Some((class, classpath)) = tag.split_once('\0') else {
                    continue;
                };
                if classpath != self.disasm_classpath {
                    continue;
                }
                self.pending_disasm.remove(class);
                self.disasm_cache.insert(class.into(), r.text.clone());
                self.panels.insert("javap".into(), r.text.clone());
                if self
                    .current_location
                    .as_ref()
                    .map(|l| l.class.as_str())
                    .unwrap_or(self.wanted_disasm_class.as_str())
                    == class
                {
                    self.install_disassembly(class, &r.text);
                }
                continue;
            }
            if !r.text.is_empty() {
                self.append_log(&format!("{}\n", r.text));
            }
            self.panels.insert(r.command.clone(), r.text.clone());
            if r.command == "exit" {
                self.session = None;
                self.step_started = None;
                if self.status != "Application finished" {
                    self.status = "Session ended".into();
                }
            }
        }
        changed
    }
    fn apply_java_state(&mut self, state: backend::State) {
        self.confirmed = state.breakpoints.into_iter().collect();
        if let Some(stack) = state.stack {
            self.java_stack = stack;
        }
        if let Some(threads) = state.threads {
            self.java_threads = threads;
        }
        match state.kind.as_str() {
            "paused" | "frame" => {
                self.java_thread = state.thread;
                self.selected_frame = state.frame;
                if let Some(location) = state.location {
                    self.apply_location(location);
                }
                if state.kind == "paused" {
                    if let Some(bp) = self.temp_relaunch_bp.take() {
                        if !self.breakpoints.contains(&bp) {
                            self.send(&format!("clear {bp}"));
                        }
                        for user_bp in self.breakpoints.clone() {
                            if user_bp != bp {
                                self.send(&format!("stop at {user_bp}"));
                            }
                        }
                    }
                    self.pause_generation += 1;
                    self.status = match self.step_started.take() {
                        Some(t) => format!("Paused ({} ms)", t.elapsed().as_millis()),
                        None => "Paused".into(),
                    };
                    self.record_stop_snapshot();
                    self.inspect("threads");
                }
                self.request_value_snapshot();
            }
            "ready" => {
                self.status = "Connected".into();
                if let Some(location) = state.location {
                    self.java_thread = state.thread;
                    self.selected_frame = state.frame;
                    self.apply_location(location);
                    self.status = "Paused".into();
                    self.request_value_snapshot();
                }
            }
            "running" => {
                self.inspection.invalidate();
            self.visualizer.invalidate();
                self.status = "Running".into();
            }
            "error" => {
                self.step_started = None;
                if self.current_line.is_some() {
                    self.inspection.stale = false;
                }
                self.output_unread = true;
                self.status = "Debugger reported an error (see Console)".into();
            }
            "exited" => {
                self.inspection.invalidate();
            self.visualizer.invalidate();
                self.session = None;
                self.confirmed.clear();
                self.status = "Application finished".into();
                self.current_line = None;
                self.current_location = None;
                self.bytecode_row = None;
                self.step_started = None;
            }
            _ => {}
        }
    }
    fn launch(&mut self, attach: bool, cx: &mut Context<Self>) {
        let classpath = self.value(0, cx);
        let source_path = self.value(1, cx);
        let target = self.value(2, cx);
        let program_args = session_state::split_program_args(&self.value(8, cx));
        let active_source = (!self.source_path.is_empty()).then(|| std::path::PathBuf::from(&self.source_path));
        self.persist_session(cx);
        self.launch_generation = self.launch_generation.wrapping_add(1);
        let generation = self.launch_generation;
        self.inspection = inspection::State::default();
        self.history.clear();
        self.attached_session = attach;
        self.java_thread = "main".into();
        self.java_stack.clear();
        self.java_threads.clear();
        self.native = native::View::default();
        self.layout.activate(dock::Tab::Source);
        if self.layout.root.pane_for(dock::Tab::Source)
            != self.layout.root.pane_for(dock::Tab::Disassembly)
        {
            self.layout.activate(dock::Tab::Disassembly);
        }
        self.reset_motion();
        self.current_location = None;
        self.bytecode_row = None;
        self.source_root = source_path.clone();
        if classpath != self.disasm_classpath {
            self.disasm_cache.clear();
            self.pending_disasm.clear();
            self.disasm_class.clear();
            self.listing = Listing::default();
        }
        self.disasm_classpath = classpath.clone();
        self.session = None;
        self.step_started = None;
        self.panels.clear();
        self.confirmed.clear();
        self.current_line = None;
        self.status = if attach {
            "Connecting debugger…".into()
        } else {
            "Compiling & starting debugger…".into()
        };
        let bg = cx.background_executor().clone();
        let class_for_disasm = if attach {
            self.source_class.clone()
        } else {
            target.clone()
        };
        cx.spawn(async move |this, cx| {
            let outcome = bg
                .spawn(async move {
                    let compile = if attach {
                        Ok(session_state::CompileOutcome::Skipped)
                    } else {
                        session_state::ensure_compiled(
                            &classpath,
                            &source_path,
                            &target,
                            active_source.as_deref(),
                            17,
                        )
                    };
                    match compile {
                        Ok(compiled) => {
                            let session = Session::start_with_args(
                                &classpath,
                                &source_path,
                                &target,
                                attach,
                                &program_args,
                            );
                            Ok((compiled, session, target))
                        }
                        Err(e) => Err(e),
                    }
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.launch_generation != generation {
                    return;
                }
                match outcome {
                    Ok((compiled, session_res, target_name)) => {
                        if let session_state::CompileOutcome::Compiled {
                            source,
                            out_dir,
                            jdk_version,
                        } = compiled
                        {
                            this.append_log(&format!(
                                "\nCompiled {} with javac -g (Java {jdk_version}) → {}\n",
                                source.display(),
                                out_dir.display()
                            ));
                            this.disasm_cache.remove(&target_name);
                            this.disasm_class.clear();
                        }
                        this.request_disassembly(&class_for_disasm);
                        match session_res {
                            Ok(s) => {
                                this.status = "Starting debugger…".into();
                                this.session = Some(s);
                                if let Some(bp) = this.temp_relaunch_bp.clone() {
                                    // During a rewind/run-to-line launch, only arm the target
                                    // breakpoint until we land there so earlier user breakpoints
                                    // don't intercept the rewind.
                                    this.send(&format!("stop at {bp}"));
                                } else {
                                    for bp in this.breakpoints.clone() {
                                        this.send(&format!("stop at {bp}"));
                                    }
                                }
                                if !attach {
                                    this.send("run");
                                }
                                this.append_log("\nDebugger connected. Starting target…\n");
                            }
                            Err(e) => {
                                this.output_unread = true;
                                this.status = "Debugger start failed (see Output)".into();
                                this.append_log(&format!("\n{e}\n"));
                            }
                        }
                    }
                    Err(error) => {
                        this.output_unread = true;
                        this.status = "Compilation failed (see Output)".into();
                        this.append_log(&format!("\n{error}\n"));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }
    fn source_breakpoint_status(&self, breakpoint: &str) -> (&'static str, &'static str) {
        if self.native.session.is_some() {
            if let Some(binding) = self
                .native
                .bindings
                .iter()
                .find(|b| b.source.as_deref() == Some(breakpoint))
            {
                return if binding.bound {
                    ("Mapped", "red")
                } else if self.native.catalog.versions.is_empty() {
                    ("Pending compilation", "orange")
                } else {
                    ("No native mapping", "orange")
                };
            }
            return ("Pending compilation", "orange");
        }
        if self.confirmed.contains(breakpoint) {
            ("Bound", "red")
        } else if self.session.is_some() {
            ("Pending", "orange")
        } else {
            ("Enabled", "red")
        }
    }
    fn record_stop_snapshot(&mut self) {
        self.history.push(history::StopSnapshot {
            location: self.current_location.clone(),
            source_class: self.source_class.clone(),
            current_line: self.current_line,
            java_thread: self.java_thread.clone(),
            selected_frame: self.selected_frame,
            java_stack: self.java_stack.clone(),
            locals: self.inspection.locals.clone(),
            watches: self.inspection.watches.clone(),
            children: self.inspection.children.clone(),
            changed: self.inspection.changed.clone(),
            viz_snapshots: self.visualizer.snapshots.clone(),
        });
    }
    fn sync_live_history_inspection(&mut self) {
        if self.history.is_replaying() {
            return;
        }
        if let Some(latest) = self.history.latest_mut() {
            latest.locals = self.inspection.locals.clone();
            latest.watches = self.inspection.watches.clone();
            latest.children = self.inspection.children.clone();
            latest.changed = self.inspection.changed.clone();
        }
    }
    fn sync_live_history_visualizer(&mut self) {
        if self.history.is_replaying() {
            return;
        }
        if let Some(latest) = self.history.latest_mut() {
            latest.viz_snapshots = self.visualizer.snapshots.clone();
        }
    }
    fn apply_history_snapshot(&mut self, idx: usize) {
        let Some(snap) = self.history.get(idx).cloned() else {
            return;
        };
        let prev_viz = idx
            .checked_sub(1)
            .and_then(|p| self.history.get(p))
            .map(|p| p.viz_snapshots.clone())
            .unwrap_or_default();
        self.java_thread = snap.java_thread;
        self.selected_frame = snap.selected_frame;
        self.java_stack = snap.java_stack;
        if let Some(loc) = snap.location {
            self.apply_location(loc);
        } else {
            self.current_line = snap.current_line;
        }
        self.inspection.locals = snap.locals;
        self.inspection.watches = snap.watches;
        self.inspection.children = snap.children;
        self.inspection.changed = snap.changed;
        self.inspection.stale = false;
        self.inspection.loading = false;
        self.visualizer.previous = prev_viz;
        self.visualizer.snapshots = snap.viz_snapshots;
        if let Some((pos, total)) = self.history.position() {
            if self.history.is_replaying() {
                let loc_label = snap
                    .current_line
                    .map(|l| format!(" ({}:{l})", snap.source_class))
                    .unwrap_or_default();
                self.status = format!("History {pos}/{total}{loc_label}");
            } else {
                self.status = "Paused (live)".into();
            }
        }
    }
    fn step_back(&mut self) {
        if let Some(idx) = self.history.step_back() {
            self.apply_history_snapshot(idx);
        } else {
            self.status = "At earliest recorded step".into();
        }
    }
    fn jump_to_live_history(&mut self) {
        if self.history.jump_to_live() {
            if let Some(last) = self.history.len().checked_sub(1) {
                self.apply_history_snapshot(last);
            }
        }
    }
    pub(crate) fn run_to_line(&mut self, line: usize, cx: &mut Context<Self>) {
        if self.session.is_none() {
            if self.native.session.is_some() {
                self.status = "Alt+Click run-to-line is available in Java sessions".into();
                return;
            }
            if !self.source_class.is_empty() {
                self.sync_target_for_active_source(false, false, cx);
                let bp = format!("{}:{line}", self.source_class);
                self.temp_relaunch_bp = Some(bp);
                self.launch_mode = LaunchMode::Java;
                self.status = format!("Launching to {}:{}…", self.source_class, line);
                self.launch(false, cx);
                return;
            }
            self.status = "Start and pause a Java session to run to line".into();
            return;
        }
        if self.current_line.is_none() {
            self.status = "Pause execution before running to line".into();
            return;
        }
        if self.step_started.is_some() {
            return;
        }
        let same_class = self.current_location.as_ref().is_some_and(|loc| {
            let outer = loc.class.split('$').next().unwrap_or(&loc.class);
            outer == self.source_class || loc.class == self.source_class
        });
        if !self.history.is_replaying() && same_class && self.current_line == Some(line) {
            self.status = format!("Already at {}:{}", self.source_class, line);
            return;
        }
        // If browsing history and Alt+Clicking a later line already in history, jump forward in history.
        if self.history.is_replaying() && same_class && self.current_line.is_some_and(|cur| line > cur) {
            if let Some(idx) = self.history.find_forward(&self.source_class, line) {
                if let Some(target) = self.history.jump_to(idx) {
                    self.apply_history_snapshot(target);
                    return;
                }
            }
        }
        // Backwards Alt+Click (only when clicking an earlier line in the same class, or already replaying history).
        if (same_class && self.current_line.is_some_and(|cur| line < cur)) || self.history.is_replaying() {
            if let Some(idx) = self.history.find_backward(&self.source_class, line) {
                if let Some(target) = self.history.jump_to(idx) {
                    self.apply_history_snapshot(target);
                    return;
                }
            }
            // If the earlier line in the same class was never visited in history, relaunch and stop at that line.
            if same_class && self.current_line.is_some_and(|cur| line < cur) && !self.attached_session {
                let bp = format!("{}:{line}", self.source_class);
                self.temp_relaunch_bp = Some(bp);
                self.status = format!("Rewinding to {}:{}…", self.source_class, line);
                self.launch(false, cx);
                return;
            }
        }
        // Forward run-to-line: return to live frontier first if replaying history.
        if self.history.is_replaying() {
            self.jump_to_live_history();
        }
        self.step_started = Some(std::time::Instant::now());
        self.status = format!("Running to {}:{}…", self.source_class, line);
        self.send(&format!("until {}:{line}", self.source_class));
    }
    fn toggle_breakpoint(&mut self, line: usize) {
        let bp = format!("{}:{line}", self.source_class);
        if self.breakpoints.remove(&bp) {
            self.confirmed.remove(&bp);
            if self.session.is_some() {
                self.send(&format!("clear {bp}"));
            }
        } else {
            self.breakpoints.insert(bp.clone());
            if self.session.is_some() {
                self.send(&format!("stop at {bp}"));
            }
        }
        if let Some(session) = &self.native.session {
            session.send(native::Action::SourceBreakpoints(
                self.breakpoints.iter().cloned().collect(),
            ));
        }
    }
    fn open_source(&mut self, cx: &mut App) {
        let path = self.value(6, cx);
        match std::fs::read_to_string(&path) {
            Ok(source) => {
                self.reset_motion();
                let class = source_class(&path, &source);
                self.open_or_activate_buffer(path, class, source, true);
                self.tab = "Source".into();
                self.status = format!("Source loaded: {}", self.value(2, cx));
                self.sync_target_for_active_source(true, false, cx);
            }
            Err(e) => {
                self.status = format!("Cannot open source: {e}");
            }
        }
    }
    fn launch_default(&mut self, cx: &mut Context<Self>) {
        if self.effective_launch_is_java() {
            self.launch(false, cx);
        } else {
            self.launch_native(cx);
        }
    }
    fn act(&mut self, action: &str, cx: &mut Context<Self>) {
        if self.native_action(action, cx) {
            return;
        }
        match action {
            "mode-java" => {
                self.launch_mode = LaunchMode::Java;
                self.status = "Launch mode: Java (JDI)".into();
                self.persist_session(cx);
            }
            "mode-native" => {
                self.launch_mode = LaunchMode::Native;
                self.status = "Launch mode: Native JIT".into();
                self.persist_session(cx);
            }
            "use-current-file" => {
                self.sync_target_for_active_source(false, true, cx);
            }
            "clear-console" => {
                self.log.clear();
                self.log_lines.clear();
                self.output_unread = false;
            }
            "launch" | "target-run" => self.launch_default(cx),
            "native-launch" => {
                self.launch_mode = LaunchMode::Native;
                self.launch_native(cx);
            }
            "native-follow" => {
                self.native.follow = !self.native.follow;
                let row_height = self.code_row_height();
                self.native.sync_code(row_height, self.native.follow);
            }
            "native-methods" => self.native.methods_open = !self.native.methods_open,
            "native-bytes" => self.native.show_bytes = !self.native.show_bytes,
            "native-registers" => self.native.show_registers = !self.native.show_registers,
            "native-pane" => {
                self.layout.activate(dock::Tab::NativeAssembly);
                self.persist_layout();
            }

            "java-launch" => {
                self.launch_mode = LaunchMode::Java;
                self.launch(false, cx);
            }
            "attach" => self.launch(true, cx),
            "end" => {
                self.launch_generation = self.launch_generation.wrapping_add(1);
                self.inspection.invalidate();
            self.visualizer.invalidate();
                self.reset_motion();
                self.native = native::View::default();
                self.session = None;
                self.step_started = None;
                self.current_line = None;
                self.current_location = None;
                self.bytecode_row = None;
                self.confirmed.clear();
                self.status = "Session ended".into();
            }
            "setup" => {
                self.setup = !self.setup;
                self.layout.activate(dock::Tab::Targets);
                self.persist_layout();
            }
            "console" => {
                self.inspector_tab = "Output".into();
                self.layout.activate(dock::Tab::Output);
                self.persist_layout();
                self.console_open = true;
            }
            "path" => self.show_file_picker(cx),
            "source-path" => {
                self.path_open = !self.path_open;
                self.layout.activate(dock::Tab::Source);
                self.persist_layout();
            }
            "layout" => {
                self.layout = dock::Layout::default();
                self.persist_layout();
                self.sidebar_width = 390.;
                self.disasm_fraction = 0.36;
                self.right_top_fraction = 0.25;
                self.right_bottom_fraction = 0.25;
                self.inspector_tab = "Watch".into();
                self.bottom_tab = "Call Stack".into();
            }
            "open" => self.open_source(cx),
            "disasm" => {
                let class = self
                    .current_location
                    .as_ref()
                    .map(|l| l.class.clone())
                    .unwrap_or_else(|| self.source_class.clone());
                let classpath = self.value(0, cx);
                let source_path = self.value(1, cx);
                if self.compile_target_if_needed(&classpath, &source_path, &class, 0) {
                    self.disasm_classpath = classpath;
                    self.disasm_class.clear();
                    self.disasm_cache.remove(&class);
                    self.request_disassembly(&class);
                    self.tab = "Source".into();
                    self.layout.activate(dock::Tab::Disassembly);
                    self.persist_layout();
                }
            }
            "refresh" => self.refresh(),
            "send" => {
                let cmd = self.value(5, cx);
                let trimmed = cmd.trim().to_string();
                if !trimmed.is_empty() {
                    if self.console_history.last() != Some(&trimmed) {
                        self.console_history.push(trimmed.clone());
                        if self.console_history.len() > 100 {
                            self.console_history.remove(0);
                        }
                    }
                    self.console_history_index = None;
                    self.send(&trimmed);
                }
            }
            "watch" => {
                let w = self.value(4, cx);
                if !w.trim().is_empty() && !self.watches.contains(&w) {
                    self.watches.push(w.clone());
                    self.request_value_snapshot();
                }
            }
            "step-back" => self.step_back(),
            "history-live" => self.jump_to_live_history(),
            "cont" if self.session.is_none() => self.launch_default(cx),
            cmd => {
                if cmd == "next" && self.history.is_replaying() {
                    if let Some(step) = self.history.step_forward() {
                        let idx = step.unwrap_or_else(|| self.history.len().saturating_sub(1));
                        self.apply_history_snapshot(idx);
                    }
                    return;
                }
                if ["cont", "next", "step", "step up", "stepi", "step out-loop"].contains(&cmd)
                    && self.history.is_replaying()
                {
                    self.jump_to_live_history();
                }
                if ["next", "step", "step up", "stepi", "step out-loop"].contains(&cmd)
                    && self.current_line.is_none()
                {
                    self.status = "Pause execution before stepping".into();
                    return;
                }
                if ["cont", "next", "step", "step up", "stepi", "step out-loop"].contains(&cmd) {
                    if self.step_started.is_some() {
                        return;
                    }
                    self.step_started = Some(std::time::Instant::now());
                    self.inspection.invalidate();
            self.visualizer.invalidate();
                    self.status = if cmd == "cont" {
                        "Running"
                    } else if cmd == "step out-loop" {
                        "Stepping out of loop…"
                    } else {
                        "Stepping…"
                    }
                    .into();
                }
                self.send(cmd);
            }
        }
    }
    fn control(
        &self,
        name: &str,
        label: &str,
        action: &str,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let tip = match action {
            "next" if self.native.session.is_some() => {
                "Next native instruction, step over calls (F10)"
            }
            "step" | "stepi" if self.native.session.is_some() => {
                "Step one native CPU instruction (F11 / Ctrl+F11)"
            }
            "step up" if self.native.session.is_some() => {
                "Run back to compiled Java code (Alt F11)"
            }
            "cont" if self.native.session.is_some() => "Continue native execution (F5)",
            "native-launch" => "Start or restart native instruction debugging",
            "java-launch" => "Start Java debugging with source breakpoints, locals, and watches",
            "native-pane" => "Show native JIT assembly",

            "cont" if self.session.is_none() && !self.breakpoints.is_empty() => {
                "Run to selected source breakpoints in Java mode (F5)"
            }
            "cont" => "Run / Continue (F5)",
            "suspend" => "Pause (F6)",
            "end" => "End debug session",
            "step-back" => "Step back in history (Shift+F10)",
            "next" if self.history.is_replaying() => "Step forward in history (F10)",
            "next" => "Step over (F10)",
            "step" => "Step into (F11)",
            "step up" => "Step out (Shift+F11)",
            "step out-loop" => "Step out of enclosing loop (Alt+F10)",
            "stepi" => "Step one JVM bytecode instruction (Ctrl+F11)",
            "console" => "Open debug console",
            "attach" => "Attach to a running JVM",
            "target-run" => "Compile if needed and launch target",
            "use-current-file" => "Set debug target to the active open source file",
            "setup" => "Show or hide classpath, source path, and attach options",
            "layout" => "Reset pane layout",
            "refresh" => "Refresh debugger inspection",
            "launch" if !self.breakpoints.is_empty() => {
                "Run to selected source breakpoints in Java mode"
            }
            "launch" if self.native.session.is_some() => "Restart native JIT target",
            "launch" if self.session.is_some() => "Restart Java target",
            "launch" if self.native.session.is_none() && !self.breakpoints.is_empty() => {
                "Run to selected source breakpoints in Java mode"
            }
            "launch" => "Start native debugging and show assembly",
            "path" => "Open a source file",
            "watch" => "Add watch expression",
            "disasm" => "Disassemble the open source class",
            _ => label,
        }
        .to_owned();
        let theme = self.theme.clone();
        let stepping = ["next", "step", "step up", "stepi", "step out-loop"].contains(&action);
        let disabled = if action == "step-back" {
            !self.history.can_step_back() || self.native.session.is_some()
        } else if self.native.session.is_some() {
            action == "step out-loop"
                || ((stepping || action == "cont" || action == "refresh") && !self.native.paused)
        } else {
            (stepping && self.current_line.is_none())
                || (self.step_started.is_some() && (stepping || action == "cont"))
                || self.session.is_none()
                    && [
                        "suspend",
                        "end",
                        "next",
                        "step",
                        "step up",
                        "step out-loop",
                        "stepi",
                        "refresh",
                    ]
                    .contains(&action)
        };
        let icon_role = match action {
            "cont" | "target-run" => "green",
            "launch" if self.session.is_some() => "blue",
            "launch" => "green",
            "end" => "red",
            _ => "foreground",
        };
        let rest_bg = self.theme.color(if action == "launch" || action == "target-run" {
            "lighter_background"
        } else {
            "dark_background"
        });
        let hover_bg = self.theme.color("selection");
        let active_bg = self.theme.color("muted");
        let action = action.to_owned();
        div()
            .id(SharedString::from(format!("control-{action}")))
            .flex()
            .items_center()
            .gap_1()
            .px_2()
            .h(px(26.))
            .rounded(px(5.))
            .cursor_pointer()
            .bg(rest_bg)
            .when(!disabled, |s| {
                s.hover(move |s| s.bg(hover_bg))
                    .active(move |s| s.bg(active_bg))
            })
            .when(disabled, |s| s.opacity(0.32).cursor(CursorStyle::Arrow))
            .tooltip(move |_, cx| {
                cx.new(|_| Tip {
                    label: tip.clone(),
                    theme: theme.clone(),
                })
                .into()
            })
            .child(
                self.icon(name)
                    .size(px(15.))
                    .text_color(self.theme.color(icon_role)),
            )
            .when(!label.is_empty(), |s| s.text_xs().child(label.to_owned()))
            .on_click(cx.listener(move |s, _, _, cx| {
                if !disabled {
                    s.act(&action, cx);
                    cx.notify();
                }
            }))
    }
    fn icon(&self, name: &str) -> Svg {
        icons::icon(name).text_color(self.theme.color("foreground"))
    }
    fn heading(&self, label: &str) -> Div {
        div()
            .text_xs()
            .text_color(self.theme.color("muted"))
            .child(label.to_owned())
    }
    fn text(&self, key: &str) -> String {
        self.panels
            .get(key)
            .cloned()
            .unwrap_or_else(|| "No data yet".into())
    }
}
fn frame_command(command: &str) -> bool {
    ["thread", "up", "down"].contains(&command)
        || ["thread ", "up ", "down "]
            .iter()
            .any(|prefix| command.starts_with(prefix))
}
fn source_class(path: &str, source: &str) -> String {
    let name = std::path::Path::new(path)
        .file_stem()
        .unwrap_or_default()
        .to_string_lossy();
    let package = source
        .lines()
        .find_map(|l| {
            l.trim()
                .strip_prefix("package ")
                .and_then(|l| l.split(';').next())
        })
        .map(str::trim);
    match package {
        Some(p) => format!("{p}.{name}"),
        None => name.into_owned(),
    }
}
fn blend(a: Rgba, b: Rgba, t: f32) -> Rgba {
    Rgba {
        r: a.r + (b.r - a.r) * t,
        g: a.g + (b.g - a.g) * t,
        b: a.b + (b.b - a.b) * t,
        a: a.a + (b.a - a.a) * t,
    }
}
fn is_java_keyword(word: &str) -> bool {
    matches!(
        word,
        "abstract"
            | "assert"
            | "boolean"
            | "break"
            | "byte"
            | "case"
            | "catch"
            | "char"
            | "class"
            | "continue"
            | "default"
            | "do"
            | "double"
            | "else"
            | "enum"
            | "extends"
            | "false"
            | "final"
            | "finally"
            | "float"
            | "for"
            | "if"
            | "implements"
            | "import"
            | "instanceof"
            | "int"
            | "interface"
            | "long"
            | "native"
            | "new"
            | "null"
            | "package"
            | "permits"
            | "private"
            | "protected"
            | "public"
            | "record"
            | "return"
            | "sealed"
            | "short"
            | "static"
            | "strictfp"
            | "super"
            | "switch"
            | "synchronized"
            | "this"
            | "throw"
            | "throws"
            | "transient"
            | "true"
            | "try"
            | "var"
            | "void"
            | "volatile"
            | "while"
            | "yield"
    )
}

fn tokenize_java_source(
    source: &str,
) -> (
    Vec<SharedString>,
    Vec<Vec<(std::ops::Range<usize>, &'static str)>>,
) {
    let mut lines = Vec::new();
    let mut highlights = Vec::new();
    let mut in_block_comment = false;

    for raw in source.lines() {
        let line = raw.replace('\t', "    ");
        let bytes = line.as_bytes();
        let mut spans = Vec::new();
        let mut i = 0;

        while i < line.len() {
            if in_block_comment {
                let start = i;
                if let Some(end_rel) = line[i..].find("*/") {
                    i += end_rel + 2;
                    in_block_comment = false;
                } else {
                    i = line.len();
                }
                spans.push((start..i, "muted"));
                continue;
            }

            let start = i;
            if line[start..].starts_with("//") {
                i = line.len();
                spans.push((start..i, "muted"));
                continue;
            }
            if line[start..].starts_with("/*") {
                i += 2;
                if let Some(end_rel) = line[i..].find("*/") {
                    i += end_rel + 2;
                } else {
                    i = line.len();
                    in_block_comment = true;
                }
                spans.push((start..i, "muted"));
                continue;
            }

            let c = line[i..].chars().next().unwrap();
            i += c.len_utf8();
            let role = if c == '"' || c == '\'' {
                let quote = c;
                let mut escaped = false;
                while i < line.len() {
                    let next = line[i..].chars().next().unwrap();
                    i += next.len_utf8();
                    if next == quote && !escaped {
                        break;
                    }
                    escaped = next == '\\' && !escaped;
                }
                Some("green")
            } else if c == '@' && i < bytes.len() && bytes[i].is_ascii_alphabetic() {
                while i < bytes.len()
                    && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_' || bytes[i] == b'.')
                {
                    i += 1;
                }
                Some("accent")
            } else if c.is_ascii_alphabetic() || c == '_' {
                while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                    i += 1;
                }
                let word = &line[start..i];
                if is_java_keyword(word) {
                    Some("magenta")
                } else if c.is_ascii_uppercase()
                    && word.chars().any(|ch| ch.is_ascii_lowercase())
                {
                    Some("blue")
                } else {
                    None
                }
            } else if c.is_ascii_digit() {
                while i < bytes.len()
                    && (bytes[i].is_ascii_hexdigit()
                        || matches!(
                            bytes[i],
                            b'x' | b'X' | b'_' | b'.' | b'l' | b'L' | b'f' | b'F' | b'd' | b'D'
                        ))
                {
                    i += 1;
                }
                Some("orange")
            } else {
                None
            };
            if let Some(role) = role {
                spans.push((start..i, role));
            }
        }
        lines.push(SharedString::from(line));
        highlights.push(spans);
    }
    (lines, highlights)
}

fn styled_source_line(
    line: SharedString,
    spans: &[(std::ops::Range<usize>, &'static str)],
    theme: &Theme,
) -> StyledText {
    if spans.is_empty() {
        return StyledText::new(line);
    }
    let styled = spans
        .iter()
        .map(|(range, role)| {
            (
                range.clone(),
                HighlightStyle {
                    color: Some(theme.color(role).into()),
                    ..Default::default()
                },
            )
        })
        .collect::<Vec<_>>();
    StyledText::new(line).with_highlights(styled)
}
struct Tip {
    label: String,
    theme: Theme,
}
impl Render for Tip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .max_w(px(600.))
            .whitespace_normal()
            .px_3()
            .py_2()
            .rounded_md()
            .bg(self.theme.color("selection"))
            .text_color(self.theme.color("foreground"))
            .font_family(self.theme.font.clone())
            .text_xs()
            .child(self.label.clone())
    }
}
fn main() {
    let cli = session_state::CliArgs::parse(std::env::args());
    if cli.help {
        println!("{}", session_state::CliArgs::usage());
        return;
    }
    let smoke_mode = cli.smoke_mode.clone();
    Application::new()
        .with_assets(icons::Icons)
        .run(move |cx: &mut App| {
            cx.set_global(Theme::load(None));
            input::bindings(cx);
            zoom::bindings(cx);
            cx.bind_keys([
                KeyBinding::new("ctrl-o", OpenFile, None),
                KeyBinding::new("ctrl-p", QuickOpenFile, None),
                KeyBinding::new("ctrl-w", CloseSourceTab, None),
                KeyBinding::new("ctrl-tab", NextSourceTab, None),
                KeyBinding::new("ctrl-shift-tab", PrevSourceTab, None),
                KeyBinding::new("alt-left", NavBack, None),
                KeyBinding::new("alt-right", NavForward, None),
                KeyBinding::new("ctrl-f", FindInFile, None),
                KeyBinding::new("f3", FindNext, None),
                KeyBinding::new("shift-f3", FindPrev, None),
                KeyBinding::new("ctrl-g", GoToLine, None),
                KeyBinding::new("up", ConsoleHistoryPrev, None),
                KeyBinding::new("down", ConsoleHistoryNext, None),
                KeyBinding::new("f5", Continue, None),
                KeyBinding::new("f10", StepOver, None),
                KeyBinding::new("shift-f10", StepBack, None),
                KeyBinding::new("alt-f10", StepOutLoop, None),
                KeyBinding::new("f11", StepInto, None),
                KeyBinding::new("ctrl-f11", StepInstruction, None),
                KeyBinding::new("shift-f11", StepOut, None),
                KeyBinding::new("f6", Pause, None),
                KeyBinding::new("ctrl-f10", NativeLine, None),
                KeyBinding::new("alt-f11", NativeReturn, None),
                KeyBinding::new("ctrl-enter", NativeRunTo, None),
                KeyBinding::new("enter", SendCommand, None),
                KeyBinding::new("escape", DismissMenu, None),
            ]);
            let cli_for_window = cli.clone();
            let window = cx
                .open_window(
                    WindowOptions {
                        app_id: Some("jf".into()),
                        window_min_size: Some(size(px(800.), px(560.))),
                        window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                            None,
                            size(px(1400.), px(900.)),
                            cx,
                        ))),
                        ..Default::default()
                    },
                    move |window, cx| {
                        window.set_window_title("jf — Java debugger");
                        let view = cx.new(|cx| Debugger::new_with_cli(cli_for_window, cx));
                        window.focus(&view.read(cx).focus);
                        view
                    },
                )
                .expect("Cannot open GPUI window");
            cx.activate(true);
            match smoke_mode.as_deref() {
                Some("--smoke-test") => smoke::run(window, cx),
                Some("--native-smoke-test") => smoke::run_native(window, cx),
                Some("--example-smoke-test") => smoke::run_examples(window, cx),
                Some("--inspection-smoke-test") => inspection::run_smoke(window, cx),
                _ => {}
            }
        });
}

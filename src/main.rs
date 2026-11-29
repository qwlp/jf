mod backend;
mod disasm;
mod dock;
mod dock_ui;
mod example_targets;
mod file_picker;
mod inspection;
mod jdk;
use disasm::{Listing, Location};
mod motion;
mod native;
mod rad_chrome;
mod zoom;
use motion::Tween;
mod icons;
mod smoke;
mod theme;
mod ui;
use theme::Theme;
mod input;
use backend::{Reply, Session};
use gpui::{div, prelude::*, px, *};

use input::TextInput;
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::mpsc,
    time::Duration,
};
actions!(
    jf,
    [
        Continue,
        StepOver,
        StepInto,
        StepOut,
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
        OpenFile
    ]
);
struct Debugger {
    native: native::View,
    text_zoom: f32,
    tab_scrolls: BTreeMap<u64, ScrollHandle>,
    tab_headers: BTreeMap<u64, (Vec<dock::Tab>, dock::Tab, u32)>,
    layout: dock::Layout,
    layout_path: Option<std::path::PathBuf>,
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
    selected_frame: usize,
    pause_generation: usize,
    console_open: bool,
    step_started: Option<std::time::Instant>,
    source_lines: Vec<SharedString>,
    bytecode_lines: Vec<SharedString>,
    editor_scroll: UniformListScrollHandle,
    hovered_control: Option<String>,
    focus: FocusHandle,
    theme: Theme,
    theme_checked: std::time::Instant,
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
    panels: BTreeMap<String, String>,
    tab: String,
    watches: Vec<String>,
    inspection: inspection::State,
    java_thread: String,
    extra_tx: mpsc::Sender<Reply>,
    extra_rx: mpsc::Receiver<Reply>,
}
impl Debugger {
    fn new(cx: &mut Context<Self>) -> Self {
        let (extra_tx, extra_rx) = mpsc::channel();
        let layout_path = if std::env::args().any(|a| {
            [
                "--smoke-test",
                "--native-smoke-test",
                "--example-smoke-test",
                "--inspection-smoke-test",
            ]
            .contains(&a.as_str())
        }) {
            None
        } else {
            Some(std::path::PathBuf::from(".jf/layout.json"))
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
                cx.background_executor()
                    .timer(Duration::from_millis(8))
                    .await;
                if this
                    .update(cx, |this, cx| {
                        let mut changed = this.poll();
                        changed |= this.advance_motion();
                        if this.theme_checked.elapsed() > Duration::from_secs(1) {
                            let theme = Theme::load(Some(&this.theme));
                            if theme != this.theme {
                                changed = true;
                                this.theme = theme.clone();
                                cx.set_global(theme);
                                for f in &this.fields {
                                    f.update(cx, |_, cx| cx.notify());
                                }
                            }
                            this.theme_checked = std::time::Instant::now();
                        }
                        if changed {
                            cx.notify();
                        }
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
        let mut debugger=Self { native: native::View::default(), text_zoom: 1., tab_scrolls: BTreeMap::new(), tab_headers: BTreeMap::new(), layout, layout_path, dragging_tab: false, focused_dock: 3, split_drag: None, disasm_width: 900., listing: Listing::default(), current_location: None, bytecode_row: None, bytecode_scroll: UniformListScrollHandle::new(), bytecode_motion: None, bytecode_scroll_motion: None, source_root: "examples".into(), disasm_fraction: 0.36, wanted_disasm_class: "Demo".into(), disasm_class: String::new(), disasm_classpath: "examples".into(), disasm_cache: BTreeMap::new(), pending_disasm: BTreeSet::new(), menu: None, right_top_fraction: 0.25, right_bottom_fraction: 0.25, editor_width: 900., focused_pane: "editor", execution_motion: None, scroll_motion: None, line_trail: None, value_changes: BTreeMap::new(), inspector_tab: "Watch".into(), bottom_tab: "Call Stack".into(), sidebar_width: 390., path_open: false, file_picker: None, selected_frame: 1, pause_generation: 0, console_open: true, step_started: None, source_lines: include_str!("../examples/Demo.java").lines().map(|l|l.replace('\t',"    ").into()).collect(), bytecode_lines: vec!["Click Disassemble to inspect JVM bytecode.".into()], editor_scroll: UniformListScrollHandle::new(), hovered_control: None, focus: cx.focus_handle(), theme: cx.global::<Theme>().clone(), theme_checked: std::time::Instant::now(), breakpoints: BTreeSet::new(), confirmed: BTreeSet::new(), source: include_str!("../examples/Demo.java").into(), source_class: "Demo".into(), source_path: "examples/Demo.java".into(), current_line: None, status: "Ready to debug".into(), setup: false, fields: ["examples", "examples", "Demo", "Demo:8", "counter", "help", "examples/Demo.java", "main"].into_iter().map(|s| cx.new(|cx| TextInput::new(s, cx))).collect(), session: None, log: "Welcome to jf. Launch a class compiled with javac -g, or attach to a JDWP address.\n".into(), panels: BTreeMap::new(), tab: "Source".into(), watches: vec![], inspection: inspection::State::default(), java_thread: "main".into(), extra_tx, extra_rx };
        if let Some(e) = layout_warning {
            debugger
                .log
                .push_str(&format!("\nCannot restore layout: {e}\n"));
        }
        debugger.request_disassembly("Demo");
        debugger
    }
    fn value(&self, i: usize, cx: &App) -> String {
        self.fields[i].read(cx).content.to_string()
    }
    fn send(&mut self, cmd: &str) {
        if frame_command(cmd) || ["run", "cont", "next", "step", "step up", "stepi"].contains(&cmd)
        {
            self.inspection.invalidate();
        }
        if let Some(s) = &self.session {
            self.log.push_str(&format!("\n› {cmd}\n"));
            s.send(cmd);
        } else {
            self.log.push_str("\nStart a session first.\n");
        }
    }
    fn inspect(&self, cmd: &str) {
        if let Some(s) = &self.session {
            s.inspect(cmd);
        }
    }
    fn refresh_stop(&mut self) {
        for cmd in ["locals", "wherei"] {
            self.inspect(cmd);
        }
    }
    fn refresh(&mut self) {
        self.refresh_stop();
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
            if r.command == "@inspect" {
                match serde_json::from_str::<inspection::Response>(&r.text) {
                    Ok(response) => {
                        let requests = self.inspection.apply(response);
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
            if r.command != "stream" {
                if let Some((name, suffix)) = r.text.trim_end().rsplit_once('[') {
                    if suffix.ends_with(']') && suffix[..suffix.len() - 1].parse::<usize>().is_ok()
                    {
                        self.java_thread = name.rsplit('\n').next().unwrap_or(name).trim().into();
                        if frame_command(&r.command) {
                            self.selected_frame = suffix[..suffix.len() - 1].parse().unwrap();
                            self.refresh_stop();
                        }
                    }
                }
            }
            if r.command == "stream" {
                self.log.push_str(&r.text);
                continue;
            }
            if r.text.contains("Breakpoint hit:") || r.text.contains("Step completed:") {
                if let Some(location) = Location::parse(&r.text) {
                    self.apply_location(location);
                }
                self.pause_generation += 1;
                self.selected_frame = 1;
                self.status = match self.step_started.take() {
                    Some(t) => format!("Paused · {} ms", t.elapsed().as_millis()),
                    None => "Paused".into(),
                };
            }
            if self.step_started.is_some()
                && ["cont", "next", "step", "step up", "stepi"].contains(&r.command.as_str())
                && (r.text.ends_with("] ")
                    || r.text.contains("not suspended")
                    || r.text.contains("Nothing suspended")
                    || r.text.contains("not running"))
            {
                self.step_started = None;
                self.status = if r.text.ends_with("] ") {
                    "Paused"
                } else {
                    "Cannot step · see Console"
                }
                .into();
            }
            if r.command == "startup" {
                self.status = if self.current_line.is_some() {
                    "Paused"
                } else {
                    "Connected"
                }
                .into();
            }
            if r.command.starts_with("stop at ")
                && (r.text.contains("Set breakpoint") || r.text.contains("Deferring breakpoint"))
            {
                self.confirmed
                    .insert(r.command.trim_start_matches("stop at ").to_owned());
            }
            if r.command == "stop" {
                self.confirmed = self
                    .breakpoints
                    .iter()
                    .filter(|bp| r.text.contains(bp.as_str()))
                    .cloned()
                    .collect();
            }
            if r.text.contains("Unable to")
                || r.text.contains("not found")
                || r.text.contains("No code at")
            {
                self.status = "Debugger reported an error · see Console".into();
            }
            if r.text.contains("The application exited") {
                self.inspection.invalidate();
                self.session = None;
                self.status = "Application finished".into();
                self.current_line = None;
                self.current_location = None;
                self.bytecode_row = None;
                self.step_started = None;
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
            if r.command == "wherei" {
                self.panels.insert("where".into(), r.text.clone());
                if self.step_started.is_none() {
                    if let Some(location) = Location::from_stack(&r.text, self.selected_frame) {
                        self.apply_location(location);
                    }
                    self.request_value_snapshot();
                }
            }
            if r.command == "locals" {
                let previous = ui::parse_locals(&self.text("locals"))
                    .into_iter()
                    .collect::<BTreeMap<_, _>>();
                for (key, value) in ui::parse_locals(&r.text) {
                    if previous.get(&key).is_some_and(|old| old != &value) {
                        self.value_changes.insert(key, std::time::Instant::now());
                    }
                }
            } else if let Some(watch) = r.command.strip_prefix("dump ") {
                if self
                    .panels
                    .get(&r.command)
                    .is_some_and(|old| old != &r.text)
                {
                    self.value_changes
                        .insert(format!("watch:{watch}"), std::time::Instant::now());
                }
            }
            self.panels.insert(r.command.clone(), r.text.clone());
            if ["run", "cont", "next", "step", "step up", "stepi"].contains(&r.command.as_str())
                && r.text.ends_with("] ")
            {
                self.refresh_stop();
            }
            if r.command == "exit" {
                self.session = None;
                self.step_started = None;
                if self.status != "Application finished" {
                    self.status = "Session ended".into();
                }
            }
        }
        if self.log.len() > 200_000 {
            let mut offset = self.log.len() - 150_000;
            while !self.log.is_char_boundary(offset) {
                offset += 1;
            }
            self.log.drain(..offset);
        }
        changed
    }
    fn launch(&mut self, attach: bool, cx: &App) {
        self.inspection = inspection::State::default();
        self.java_thread = "main".into();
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
        self.source_root = self.value(1, cx);
        let classpath = self.value(0, cx);
        if classpath != self.disasm_classpath {
            self.disasm_cache.clear();
            self.pending_disasm.clear();
            self.disasm_class.clear();
            self.listing = Listing::default();
        }
        self.disasm_classpath = classpath;
        let class = if attach {
            self.source_class.clone()
        } else {
            self.value(2, cx)
        };
        self.request_disassembly(&class);
        self.session = None;
        self.step_started = None;
        match Session::start(
            &self.value(0, cx),
            &self.value(1, cx),
            &self.value(2, cx),
            attach,
        ) {
            Ok(s) => {
                self.panels.clear();
                self.confirmed.clear();
                self.current_line = None;
                self.status = "Starting debugger…".into();
                self.session = Some(s);
                for bp in self.breakpoints.clone() {
                    self.send(&format!("stop at {bp}"));
                }
                if !attach {
                    self.send("run");
                }
                self.log
                    .push_str("\nDebugger connected. Starting target…\n");
            }
            Err(e) => self.log.push_str(&format!("\n{e}\n")),
        }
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
                self.source_class = source_class(&path, &source);
                self.source_lines = source
                    .lines()
                    .map(|l| l.replace('\t', "    ").into())
                    .collect();
                self.source = source;
                self.source_path = path;
                self.tab = "Source".into();
                self.status = "Source loaded · click the gutter to toggle breakpoints".into();
                match example_targets::for_source(std::path::Path::new(&self.source_path)) {
                    Ok(Some(target)) if self.session.is_none() && self.native.session.is_none() => {
                        let changed = self.value(2, cx) != target.main_class
                            || self.value(0, cx) != target.classpath;
                        if changed {
                            self.breakpoints.clear();
                            self.confirmed.clear();
                            self.watches.clear();
                            self.panels.clear();
                            self.inspection = inspection::State::default();
                            self.native = native::View::default();
                        }
                        for (index, value) in [
                            (0, target.classpath.clone()),
                            (1, target.source_path.clone()),
                            (2, target.main_class.clone()),
                            (7, target.native_method),
                        ] {
                            self.fields[index] = cx.new(|cx| TextInput::new(&value, cx));
                        }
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
                        self.status = format!("{} · ready", target.main_class);
                    }
                    Ok(_) => {
                        self.status = format!("Source loaded · target: {}", self.value(2, cx));
                    }
                    Err(error) => self.status = error,
                }
            }
            Err(e) => {
                self.status = format!("Cannot open source: {e}");
            }
        }
    }
    fn launch_default(&mut self, cx: &App) {
        if self.session.is_some() || !self.breakpoints.is_empty() {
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
            "launch" => self.launch_default(cx),
            "native-launch" => self.launch_native(cx),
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

            "java-launch" => self.launch(false, cx),
            "attach" => self.launch(true, cx),
            "end" => {
                self.inspection.invalidate();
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
                self.disasm_class.clear();
                self.disasm_cache.remove(&class);
                self.request_disassembly(&class);
                self.tab = "Source".into();
                self.layout.activate(dock::Tab::Disassembly);
                self.persist_layout();
            }
            "refresh" => self.refresh(),
            "send" => {
                self.send(&self.value(5, cx));
            }
            "watch" => {
                let w = self.value(4, cx);
                if !w.trim().is_empty() && !self.watches.contains(&w) {
                    self.watches.push(w.clone());
                    self.request_value_snapshot();
                }
            }
            "cont" if self.session.is_none() => self.launch_default(cx),
            cmd => {
                if ["next", "step", "step up", "stepi"].contains(&cmd)
                    && self.current_line.is_none()
                {
                    self.status = "Pause execution before stepping".into();
                    return;
                }
                if ["cont", "next", "step", "step up", "stepi"].contains(&cmd) {
                    if self.step_started.is_some() {
                        return;
                    }
                    self.step_started = Some(std::time::Instant::now());
                    self.inspection.invalidate();
                    self.status = if cmd == "cont" {
                        "Running"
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
                "Next native instruction (step over calls) · F10"
            }
            "step" | "stepi" if self.native.session.is_some() => {
                "Step one native CPU instruction · F11 / Ctrl+F11"
            }
            "step up" if self.native.session.is_some() => {
                "Run back to compiled Java code · Alt F11"
            }
            "cont" if self.native.session.is_some() => "Continue native execution · F5",
            "native-launch" => "Start or restart native instruction debugging",
            "java-launch" => "Start Java debugging with source breakpoints, locals, and watches",
            "native-pane" => "Show native JIT assembly",

            "cont" if self.session.is_none() && !self.breakpoints.is_empty() => {
                "Run to selected source breakpoints in Java mode · F5"
            }
            "cont" => "Run / Continue · F5",
            "suspend" => "Pause · F6",
            "end" => "End debug session",
            "next" => "Step over · F10",
            "step" => "Step into · F11",
            "step up" => "Step out · Shift+F11",
            "stepi" => "Step one JVM bytecode instruction · Ctrl+F11",
            "console" => "Open debug console",
            "attach" => "Attach to a running JVM",
            "setup" => "Configure debug target",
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
        let stepping = ["next", "step", "step up", "stepi"].contains(&action);
        let disabled = if self.native.session.is_some() {
            (stepping || action == "cont" || action == "refresh") && !self.native.paused
        } else {
            (stepping && self.current_line.is_none())
                || (self.step_started.is_some() && (stepping || action == "cont"))
                || self.session.is_none()
                    && [
                        "suspend", "end", "next", "step", "step up", "stepi", "refresh",
                    ]
                    .contains(&action)
        };
        let hovered = self.hovered_control.as_deref() == Some(action) && !disabled;
        let hover_action = action.to_owned();
        let animation = SharedString::from(format!("hover-{action}-{hovered}"));
        let icon_role = match action {
            "cont" => "green",
            "launch" if self.session.is_some() => "blue",
            "launch" => "green",
            "end" => "red",
            _ => "foreground",
        };
        let base = self.theme.color("dark_background");
        let hover = self.theme.color("selection");
        let (from, to) = if hovered {
            (base, hover)
        } else {
            (hover, base)
        };
        let action = action.to_owned();
        div()
            .id(SharedString::from(format!("control-{action}")))
            .flex()
            .items_center()
            .gap_2()
            .px_2()
            .h(px(27.))
            .rounded_full()
            .cursor_pointer()
            .bg(self.theme.color(if action == "launch" {
                "selection"
            } else {
                "lighter_background"
            }))
            .when(disabled, |s| s.opacity(0.35).cursor(CursorStyle::Arrow))
            .on_hover(cx.listener(move |s, hovered, _, cx| {
                if *hovered {
                    s.hovered_control = Some(hover_action.clone());
                } else if s.hovered_control.as_deref() == Some(&hover_action) {
                    s.hovered_control = None;
                }
                cx.notify();
            }))
            .active(|s| s.bg(self.theme.color("muted")))
            .tooltip(move |_, cx| {
                cx.new(|_| Tip {
                    label: tip.clone(),
                    theme: theme.clone(),
                })
                .into()
            })
            .child(self.icon(name).text_color(self.theme.color(icon_role)))
            .when(!label.is_empty(), |s| s.child(label.to_owned()))
            .on_click(cx.listener(move |s, _, _, cx| {
                if !disabled {
                    s.act(&action, cx);
                    cx.notify();
                }
            }))
            .with_animation(
                animation,
                Animation::new(Duration::from_millis(110)),
                move |s, d| {
                    s.bg(Rgba {
                        r: from.r + (to.r - from.r) * d,
                        g: from.g + (to.g - from.g) * d,
                        b: from.b + (to.b - from.b) * d,
                        a: 1.0,
                    })
                },
            )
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
fn java_line(line: &str, theme: &Theme) -> StyledText {
    let mut spans = Vec::new();
    let mut i = 0;
    while i < line.len() {
        let start = i;
        let c = line[i..].chars().next().unwrap();
        i += c.len_utf8();
        let role = if line[start..].starts_with("//") {
            i = line.len();
            Some("muted")
        } else if c == '"' || c == '\'' {
            let quote = c;
            let mut escaped = false;
            while i < line.len() {
                let next = line[i..].chars().next().unwrap();
                i += next.len_utf8();
                if next == quote && !escaped {
                    break;
                }
                if next == '\\' {
                    escaped = !escaped;
                } else {
                    escaped = false;
                }
            }
            Some("green")
        } else if c.is_ascii_alphabetic() || c == '_' {
            while i < line.len()
                && (line.as_bytes()[i].is_ascii_alphanumeric() || line.as_bytes()[i] == b'_')
            {
                i += 1;
            }
            if [
                "public",
                "private",
                "protected",
                "class",
                "static",
                "void",
                "int",
                "long",
                "boolean",
                "return",
                "for",
                "while",
                "if",
                "else",
                "new",
                "throws",
                "throw",
                "try",
                "catch",
                "package",
                "import",
                "final",
                "null",
                "true",
                "false",
            ]
            .contains(&&line[start..i])
            {
                Some("magenta")
            } else {
                None
            }
        } else if c.is_ascii_digit() {
            while i < line.len() && line.as_bytes()[i].is_ascii_digit() {
                i += 1;
            }
            Some("orange")
        } else {
            None
        };
        if let Some(role) = role {
            spans.push((
                start..i,
                HighlightStyle {
                    color: Some(theme.color(role).into()),
                    ..Default::default()
                },
            ));
        }
    }
    StyledText::new(line.to_owned()).with_highlights(spans)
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
    Application::new()
        .with_assets(icons::Icons)
        .run(|cx: &mut App| {
            cx.set_global(Theme::load(None));
            input::bindings(cx);
            zoom::bindings(cx);
            cx.bind_keys([
                KeyBinding::new("ctrl-o", OpenFile, None),
                KeyBinding::new("f5", Continue, None),
                KeyBinding::new("f10", StepOver, None),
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
                    |window, cx| {
                        window.set_window_title("jf — Java debugger");
                        let view = cx.new(Debugger::new);
                        window.focus(&view.read(cx).focus);
                        view
                    },
                )
                .expect("Cannot open GPUI window");
            cx.activate(true);
            if std::env::args().any(|a| a == "--smoke-test") {
                smoke::run(window, cx);
            } else if std::env::args().any(|a| a == "--native-smoke-test") {
                smoke::run_native(window, cx);
            } else if std::env::args().any(|a| a == "--example-smoke-test") {
                smoke::run_examples(window, cx);
            } else if std::env::args().any(|a| a == "--inspection-smoke-test") {
                inspection::run_smoke(window, cx);
            }
        });
}

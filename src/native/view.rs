use super::{Action as NativeAction, CompiledMethod, Event, Session as NativeSession, Snapshot};
use crate::*;

use std::collections::HashSet;

pub struct View {
    pub session: Option<NativeSession>,
    pub paused: bool,
    pub finished: bool,
    pub snapshot: Option<Snapshot>,
    pub message: String,
    pub scroll: UniformListScrollHandle,
    pub pending_step: bool,
    pub follow: bool,
    pub show_bytes: bool,
    pub show_registers: bool,
    pub code: Vec<super::Instruction>,
    pub method: Option<CompiledMethod>,
    pub last_instruction: Option<super::Instruction>,
    pub changes: BTreeMap<String, String>,
    pub catalog: super::Catalog,
    pub bindings: Vec<super::control::Breakpoint>,
    pub bound_addresses: HashSet<u64>,
    pub selected_address: Option<u64>,
    pub shown_version: Option<u64>,
    pub methods_open: bool,
    pub thread_lock: bool,
}
impl Default for View {
    fn default() -> Self {
        Self {
            session: None,
            paused: false,
            finished: false,
            snapshot: None,
            message: "Launch a native JIT session to inspect and step through machine code.".into(),
            scroll: UniformListScrollHandle::new(),
            pending_step: false,
            follow: true,
            show_bytes: false,
            show_registers: true,
            code: Vec::new(),
            method: None,
            last_instruction: None,
            changes: BTreeMap::new(),
            catalog: super::Catalog::default(),
            bindings: Vec::new(),
            bound_addresses: HashSet::new(),
            selected_address: None,
            shown_version: None,
            methods_open: false,
            thread_lock: false,
        }
    }
}
impl View {
    pub(crate) fn record_stop(&mut self, snapshot: Snapshot, row_height: f32) {
        if let Some(old) = self
            .snapshot
            .as_ref()
            .filter(|old| old.thread == snapshot.thread)
        {
            if old.pc != snapshot.pc || old.registers != snapshot.registers {
                self.last_instruction = old
                    .instructions
                    .iter()
                    .find(|i| i.address == old.pc)
                    .cloned();
                self.changes = snapshot
                    .registers
                    .iter()
                    .filter(|(name, _)| !["rip", "pc"].contains(&name.as_str()))
                    .filter_map(|(name, value)| {
                        old.registers
                            .iter()
                            .find(|(n, _)| n == name)
                            .filter(|(_, previous)| previous != value)
                            .map(|(_, previous)| (name.clone(), previous.clone()))
                    })
                    .collect();
            }
        } else {
            self.last_instruction = None;
            self.changes.clear();
        }
        self.snapshot = Some(snapshot);
        self.pending_step = false;
        self.sync_code(row_height, false);
    }
    pub(crate) fn sync_code(&mut self, row_height: f32, center: bool) {
        let Some(snapshot) = &self.snapshot else {
            return;
        };
        let same_region = self.code.first().map(|i| i.address)
            == snapshot.instructions.first().map(|i| i.address);
        if self.follow || self.code.is_empty() || same_region {
            self.shown_version = self.catalog.at(snapshot.pc).map(|v| v.id);
            self.code = snapshot.instructions.clone();
            self.method = snapshot.method.clone();
            if !same_region {
                // Coordinates from the old function have no meaning in this listing.
                self.scroll
                    .0
                    .borrow()
                    .base_handle
                    .set_offset(point(px(0.), px(0.)));
            }
        }
        if !self.follow {
            return;
        }
        let Some(row) = self.code.iter().position(|i| i.address == snapshot.pc) else {
            return;
        };
        let handle = self.scroll.0.borrow().base_handle.clone();
        let height = f32::from(handle.bounds().size.height);
        if center || height < row_height * 2. {
            self.scroll.scroll_to_item(
                row,
                if center {
                    ScrollStrategy::Center
                } else {
                    ScrollStrategy::Top
                },
            );
        } else {
            let mut offset = handle.offset();
            offset.y = px(crate::motion::follow_offset(
                row + 1,
                self.code.len(),
                height,
                f32::from(offset.y),
                row_height,
            ));
            handle.set_offset(offset);
        }
    }
}

impl Debugger {
    pub(crate) fn launch_native(&mut self, cx: &App) {
        let classpath = self.value(0, cx);
        let source_path = self.value(1, cx);
        let main_class = self.value(2, cx);
        let program_args = crate::session_state::split_program_args(&self.value(8, cx));
        let method = self.value(7, cx);
        self.persist_session(cx);
        if !self.compile_target_if_needed(&classpath, &source_path, &main_class, 24) {
            return;
        }
        self.session = None;
        self.inspection.invalidate();
        self.native = View::default();
        self.reset_motion();
        self.current_line = None;
        self.current_location = None;
        self.bytecode_row = None;
        self.step_started = None;
        self.panels.clear();
        self.confirmed.clear();
        self.source_root = source_path;
        self.disasm_classpath = classpath.clone();
        self.disasm_cache.clear();
        self.pending_disasm.clear();
        self.disasm_class.clear();
        self.native.message = "Starting native JIT session…".into();
        self.status = self.native.message.clone();
        self.native.session = Some(NativeSession::start_options(
            classpath,
            main_class,
            self.breakpoints.iter().cloned().collect(),
            method,
            program_args,
        ));
        self.layout.activate(dock::Tab::NativeAssembly);
        self.persist_layout();
    }
    pub(crate) fn native_action(&mut self, action: &str, cx: &App) -> bool {
        let Some(session) = &self.native.session else {
            return false;
        };
        if ["native-run-to", "native-breakpoint"].contains(&action)
            && self.native.shown_version.is_some_and(|id| {
                self.native
                    .catalog
                    .versions
                    .iter()
                    .find(|v| v.id == id)
                    .is_some_and(|v| !v.live)
            })
        {
            self.native.message = "Unloaded compilation (inspection only)".into();
            return true;
        }
        let command = match action {
            "cont" => NativeAction::Continue,
            "next" => NativeAction::Next,
            "step" | "stepi" => NativeAction::Step,
            "suspend" => NativeAction::Pause,
            "refresh" => NativeAction::Refresh,
            "native-method" => NativeAction::RunToMethod(self.value(7, cx)),
            "native-line" => NativeAction::NextLine,
            "native-return" | "step up" => NativeAction::ReturnToJava,
            "native-run-to" => {
                let Some(address) = self.native.selected_address else {
                    return true;
                };
                NativeAction::RunTo(address)
            }
            "native-breakpoint" => {
                let Some(address) = self.native.selected_address else {
                    return true;
                };
                NativeAction::ToggleBreakpoint(address)
            }
            "native-thread-lock" => {
                self.native.thread_lock = !self.native.thread_lock;
                NativeAction::ThreadLock(self.native.thread_lock)
            }
            "send" | "watch" => {
                self.append_log(
                    "\nJava console commands and watches require a Java debug session.\n",
                );
                return true;
            }
            _ => return false,
        };
        if matches!(
            command,
            NativeAction::Continue
                | NativeAction::Next
                | NativeAction::Step
                | NativeAction::NextLine
                | NativeAction::ReturnToJava
                | NativeAction::RunTo(_)
                | NativeAction::RunToMethod(_)
        ) {
            if !self.native.paused {
                return true;
            }
            self.native.paused = false;
            self.native.pending_step = matches!(
                command,
                NativeAction::Next
                    | NativeAction::Step
                    | NativeAction::NextLine
                    | NativeAction::ReturnToJava
                    | NativeAction::RunTo(_)
                    | NativeAction::RunToMethod(_)
            );
            self.status = if self.native.pending_step {
                "Stepping…"
            } else {
                "Native running"
            }
            .into();
            self.native.message = self.status.clone();
            if !self.native.pending_step {
                self.current_line = None;
                self.current_location = None;
                self.bytecode_row = None;
                self.execution_motion = None;
            }
        }
        session.send(command);
        true
    }
    pub(crate) fn poll_native(&mut self) -> bool {
        let events = self
            .native
            .session
            .as_ref()
            .map(|s| s.rx.try_iter().collect::<Vec<_>>())
            .unwrap_or_default();
        let changed = !events.is_empty();
        for event in events {
            match event {
                Event::Log(text) => self.append_log(&text),
                Event::Catalog(catalog) => {
                    self.native.catalog = catalog;
                }
                Event::Breakpoints(bindings) => {
                    self.native.bound_addresses = bindings
                        .iter()
                        .filter(|b| b.bound)
                        .flat_map(|b| b.addresses.iter().copied())
                        .collect();
                    self.native.bindings = bindings;
                }
                Event::Listing {
                    version,
                    instructions,
                } => {
                    self.native.follow = false;
                    self.native.shown_version = Some(version.id);
                    self.native.code = instructions;
                    self.native.method = Some(version.method);
                    self.native
                        .scroll
                        .0
                        .borrow()
                        .base_handle
                        .set_offset(point(px(0.), px(0.)));
                }
                Event::Notice(message) => {
                    self.native.message = message.clone();
                    self.status = message;
                }

                Event::Running => {
                    self.native.paused = false;
                    self.status = if self.native.pending_step {
                        "Stepping…"
                    } else {
                        "Native running"
                    }
                    .into();
                    self.native.message = self.status.clone();
                }
                Event::Stopped(snapshot) => {
                    self.native.paused = true;
                    self.pause_generation += 1;
                    self.status = format!(
                        "{} (thread {}, {:#x})",
                        if snapshot.reason == "signal-received" {
                            "Paused on signal"
                        } else {
                            "Paused"
                        },
                        snapshot.thread,
                        snapshot.pc
                    );
                    self.native.message = self.status.clone();
                    let location = snapshot
                        .method
                        .as_ref()
                        .and_then(|m| m.location(snapshot.pc));
                    if let Some(loc) = location.filter(|l| l.line > 0 && l.bci >= 0) {
                        let class = loc.class_name();
                        self.apply_location(Location {
                            class,
                            method: loc.method.clone(),
                            line: loc.line,
                            bci: u32::try_from(loc.bci).ok(),
                        });
                    } else {
                        self.current_line = None;
                        self.current_location = None;
                        self.bytecode_row = None;
                        self.execution_motion = None;
                    }
                    let pc = snapshot.pc;
                    self.native.record_stop(snapshot, self.code_row_height());
                    if self.native.follow {
                        if let Some(row) = self.native.code.iter().position(|i| i.address == pc) {
                            self.follow_native(row, false);
                        }
                    }
                }
                Event::Exited => {
                    self.native.session = None;
                    self.native.paused = false;
                    self.native.finished = true;
                    for version in &mut self.native.catalog.versions {
                        version.live = false;
                    }
                    for binding in &mut self.native.bindings {
                        binding.bound = false;
                        binding.note = "Process exited".into();
                    }
                    self.native.pending_step = false;
                    self.native.message =
                        "Program finished — showing last assembly and register values".into();
                    self.status = self.native.message.clone();
                    self.current_line = None;
                    self.current_location = None;
                    self.bytecode_row = None;
                    self.execution_motion = None;
                }
                Event::Failed(error) => {
                    self.native.session = None;
                    self.native.paused = false;
                    self.native.pending_step = false;
                    self.native.message = format!("Native debugger: {error}");
                    self.status = self.native.message.clone();
                    self.log.push_str(&format!("\n{}\n", self.status));
                }
            }
        }
        changed
    }
    fn native_button(
        &self,
        icon: &str,
        tip: &str,
        action: &'static str,
        active: bool,
        enabled: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let tip = tip.to_owned();
        let theme = self.theme.clone();
        div()
            .id(action)
            .debug_selector(move || action.into())
            .size(px(25.))
            .flex()
            .items_center()
            .justify_center()
            .flex_shrink_0()
            .rounded(px(3.))
            .cursor_pointer()
            .opacity(if enabled { 1. } else { 0.3 })
            .bg(self
                .theme
                .color(if active { "selection" } else { "background" }))
            .child(
                self.icon(icon)
                    .size(px(15.))
                    .text_color(self.theme.color(if active { "accent" } else { "muted" })),
            )
            .hover(|s| s.bg(self.theme.color("lighter_background")))
            .tooltip(move |_, cx| {
                cx.new(|_| Tip {
                    label: tip.clone(),
                    theme: theme.clone(),
                })
                .into()
            })
            .on_click(cx.listener(move |s, _, _, cx| {
                if enabled {
                    s.act(action, cx);
                    cx.notify();
                }
            }))
    }
    fn native_code_row(
        &self,
        instruction: &super::Instruction,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let pc = self.native.snapshot.as_ref().map(|s| s.pc);
        let active =
            (self.native.paused || self.native.pending_step) && pc == Some(instruction.address);
        let previous = self
            .native
            .last_instruction
            .as_ref()
            .is_some_and(|i| i.address == instruction.address)
            && !active;
        let base = self
            .native
            .code
            .first()
            .map(|i| i.address)
            .unwrap_or(instruction.address);
        let address = instruction.address;
        let detail = format!("{address:#x}  {}", instruction.bytes);
        let theme = self.theme.clone();
        let mapping = instruction.location.as_ref().filter(|m| m.line > 0);
        let source = mapping.map(|m| {
            format!(
                "{}::{}{} line {} BCI {}",
                m.class_name(),
                m.method,
                m.signature,
                m.line,
                m.bci
            )
        });
        let source_theme = self.theme.clone();
        let bound = self.native.bound_addresses.contains(&address);
        let selected = self.native.selected_address == Some(address);
        let row = div()
            .debug_selector(move || format!("native-{address:x}"))
            .id(SharedString::from(format!("native-{address:x}")))
            .h(px(self.code_row_height()))
            .flex()
            .items_center()
            .gap_2()
            .px_2()
            .whitespace_nowrap()
            .on_click(cx.listener(move |s, _, _, cx| {
                s.native.selected_address = Some(address);
                cx.notify();
            }))
            .bg(if active {
                self.theme.color("selection")
            } else if selected {
                blend(
                    self.theme.color("background"),
                    self.theme.color("blue"),
                    0.13,
                )
            } else if previous {
                blend(
                    self.theme.color("background"),
                    self.theme.color("accent"),
                    0.06,
                )
            } else {
                self.theme.color("background")
            })
            .child(
                div()
                    .id(("native-bp", address as usize))
                    .debug_selector(move || format!("native-bp-{address:x}"))
                    .size(px(16.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .child(
                        div()
                            .size(px(7.))
                            .rounded_full()
                            .bg(self
                                .theme
                                .color(if bound { "red" } else { "lighter_background" })),
                    )
                    .on_click(cx.listener(move |s, _, _, cx| {
                        s.native.selected_address = Some(address);
                        s.act("native-breakpoint", cx);
                        cx.notify();
                    })),
            )
            .child(
                div()
                    .w(px(16.))
                    .flex_shrink_0()
                    .when(active, |cell| {
                        cell.child(
                            self.icon("play")
                                .size(px(12.))
                                .text_color(self.theme.color("accent")),
                        )
                    })
                    .when(previous, |cell| {
                        cell.child(
                            div()
                                .size(px(4.))
                                .rounded_full()
                                .bg(self.theme.color("muted")),
                        )
                    }),
            )
            .child(
                div()
                    .id(("native-address", address as usize))
                    .w(px(78. * self.text_zoom))
                    .flex_shrink_0()
                    .text_color(self.theme.color(if active { "accent" } else { "muted" }))
                    .child(format!("+{:04x}", address - base))
                    .tooltip(move |_, cx| {
                        cx.new(|_| Tip {
                            label: detail.clone(),
                            theme: theme.clone(),
                        })
                        .into()
                    }),
            )
            .child(
                div()
                    .id(("native-line", address as usize))
                    .w(px(38. * self.text_zoom))
                    .flex_shrink_0()
                    .text_color(self.theme.color("blue"))
                    .child(mapping.map(|m| format!("L{}", m.line)).unwrap_or_default())
                    .tooltip(move |_, cx| {
                        cx.new(|_| Tip {
                            label: source
                                .clone()
                                .unwrap_or_else(|| "No Java source mapping".into()),
                            theme: source_theme.clone(),
                        })
                        .into()
                    }),
            );
        row.when(self.native.show_bytes, |row| {
            row.child(
                div()
                    .w(px(180. * self.text_zoom))
                    .flex_shrink_0()
                    .truncate()
                    .text_color(self.theme.color("muted"))
                    .child(instruction.bytes.clone()),
            )
        })
        .child(
            div()
                .flex_shrink_0()
                .pr_4()
                .child(native_assembly_text(&instruction.text, &self.theme)),
        )
    }
    fn native_register(&self, name: &str, value: &str) -> Stateful<Div> {
        let previous = self.native.changes.get(name);
        let changed = previous.is_some();
        let tip = format!(
            "{name}\n{}",
            previous
                .map(|old| format!("{old} → {value}"))
                .unwrap_or_else(|| value.to_owned())
        );
        let theme = self.theme.clone();
        div()
            .id(SharedString::from(format!("register-{name}")))
            .w(px(170.))
            .h(px(38.))
            .px_2()
            .rounded(px(3.))
            .flex()
            .flex_col()
            .justify_center()
            .flex_shrink_0()
            .text_xs()
            .bg(if changed {
                blend(
                    self.theme.color("background"),
                    self.theme.color("accent"),
                    0.10,
                )
            } else {
                self.theme.color("background")
            })
            .child(
                div()
                    .flex()
                    .gap_2()
                    .child(
                        div()
                            .text_color(self.theme.color(if changed { "accent" } else { "muted" }))
                            .child(name.to_owned()),
                    )
                    .when(changed, |s| {
                        s.child(
                            div()
                                .size(px(4.))
                                .rounded_full()
                                .bg(self.theme.color("accent")),
                        )
                    }),
            )
            .child(
                div()
                    .text_color(
                        self.theme
                            .color(if changed { "accent" } else { "foreground" }),
                    )
                    .child(value.to_owned()),
            )
            .tooltip(move |_, cx| {
                cx.new(|_| Tip {
                    label: tip.clone(),
                    theme: theme.clone(),
                })
                .into()
            })
    }
    fn native_versions(&self, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("native-version-list")
            .max_h(px(165.))
            .overflow_y_scroll()
            .flex_shrink_0()
            .p_1()
            .border_b_1()
            .border_color(self.theme.color("selection"))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .p_1()
                    .child(self.icon("code").size(px(14.)))
                    .child(div().flex_1().min_w_0().child(self.fields[7].clone()))
                    .child(self.native_button(
                        "play",
                        "Run to this method",
                        "native-method",
                        false,
                        self.native.paused,
                        cx,
                    ))
                    .child(self.native_button(
                        "refresh",
                        "Restart at this method",
                        "native-launch",
                        false,
                        true,
                        cx,
                    )),
            )
            .children(self.native.catalog.versions.iter().rev().map(|version| {
                let id = version.id;
                let name = format!("{}{}", version.method.method, version.method.signature);
                let tip = format!(
                    "{} v{} ({:#x}, {})",
                    version.method.label(),
                    version.revision,
                    version.method.address,
                    if !version.live {
                        "unloaded (inspection only)"
                    } else if version.latest {
                        "live (newest compilation)"
                    } else {
                        "live (older compilation)"
                    }
                );
                let theme = self.theme.clone();
                div()
                    .id(("native-version", id as usize))
                    .h(px(26.))
                    .flex()
                    .items_center()
                    .px_2()
                    .gap_2()
                    .text_xs()
                    .cursor_pointer()
                    .hover(|s| s.bg(self.theme.color("selection")))
                    .child(
                        div()
                            .size(px(5.))
                            .rounded_full()
                            .bg(self
                                .theme
                                .color(if version.live { "green" } else { "muted" })),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .child(format!("{} v{}", version.method.method, version.revision)),
                    )
                    .child(
                        div()
                            .id(("native-run-method", id as usize))
                            .size(px(22.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(self.icon("play").size(px(13.)))
                            .on_click(cx.listener(move |s, _, _, cx| {
                                s.fields[7] = cx.new(|cx| TextInput::new(&name, cx));
                                s.act("native-method", cx);
                                cx.stop_propagation();
                                cx.notify();
                            })),
                    )
                    .tooltip(move |_, cx| {
                        cx.new(|_| Tip {
                            label: tip.clone(),
                            theme: theme.clone(),
                        })
                        .into()
                    })
                    .on_click(cx.listener(move |s, _, _, cx| {
                        if s.native.paused {
                            if let Some(session) = &s.native.session {
                                session.send(NativeAction::Inspect(id));
                                s.native.methods_open = false;
                                cx.notify();
                                return;
                            }
                        }
                        if let Some(version) = s
                            .native
                            .catalog
                            .versions
                            .iter()
                            .find(|v| v.id == id)
                            .cloned()
                        {
                            match super::catalog::saved_instructions(
                                &version.method,
                                std::path::Path::new("."),
                            ) {
                                Ok(instructions) => {
                                    s.native.follow = false;
                                    s.native.shown_version = Some(id);
                                    s.native.method = Some(version.method);
                                    s.native.code = instructions;
                                    s.native
                                        .scroll
                                        .0
                                        .borrow()
                                        .base_handle
                                        .set_offset(point(px(0.), px(0.)));
                                }
                                Err(error) => s.native.message = error,
                            }
                        }
                        s.native.methods_open = false;
                        cx.notify();
                    }))
            }))
    }
    pub(crate) fn native_pane(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let snapshot = self.native.snapshot.as_ref();
        let version = self
            .native
            .shown_version
            .and_then(|id| self.native.catalog.versions.iter().find(|v| v.id == id));
        let live = version.is_none_or(|v| v.live);
        let title = self
            .native
            .method
            .as_ref()
            .map(|m| {
                format!(
                    "{}{}",
                    m.method,
                    version
                        .map(|v| format!(" v{}", v.revision))
                        .unwrap_or_default()
                )
            })
            .unwrap_or_else(|| {
                if self.native.code.is_empty() {
                    "Native Assembly".into()
                } else {
                    "JVM".into()
                }
            });
        let full_title = self
            .native
            .method
            .as_ref()
            .map(CompiledMethod::label)
            .unwrap_or_else(|| "JVM / native runtime".into());
        let pc_in_view =
            snapshot.is_none_or(|s| self.native.code.iter().any(|i| i.address == s.pc));
        let step_text = self
            .native
            .last_instruction
            .as_ref()
            .map(|i| format!("{:#x}   {}", i.address, i.text))
            .unwrap_or_else(|| "F11 / F10".into());
        let register_tip = format!(
            "CPU registers ({} changed; hover a value for before/after)",
            self.native.changes.len()
        );
        let unresolved = self
            .native
            .bindings
            .iter()
            .filter(|b| b.source.is_some() && !b.bound)
            .collect::<Vec<_>>();
        let breakpoint_tip = if unresolved.is_empty() {
            "Toggle breakpoint on selected instruction".into()
        } else {
            unresolved
                .iter()
                .map(|b| format!("{}: {}", b.key, b.note))
                .collect::<Vec<_>>()
                .join("\n")
        };
        let theme = self.theme.clone();
        div()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .flex()
            .flex_col()
            .overflow_hidden()
            .child(
                div()
                    .h(px(32.))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .gap_1()
                    .px_1()
                    .child(
                        div()
                            .id("native-title")
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_xs()
                            .text_color(self.theme.color(if live { "foreground" } else { "muted" }))
                            .child(title)
                            .tooltip(move |_, cx| {
                                cx.new(|_| Tip {
                                    label: full_title.clone(),
                                    theme: theme.clone(),
                                })
                                .into()
                            }),
                    )
                    .child(self.native_button(
                        "versions",
                        "Methods and compilation versions",
                        "native-methods",
                        self.native.methods_open,
                        true,
                        cx,
                    ))
                    .child(self.native_button(
                        "bug",
                        &breakpoint_tip,
                        "native-breakpoint",
                        !unresolved.is_empty(),
                        self.native.paused && self.native.selected_address.is_some() && live,
                        cx,
                    ))
                    .child(self.native_button(
                        "target",
                        "Run to selected instruction (Ctrl Enter)",
                        "native-run-to",
                        false,
                        self.native.paused && self.native.selected_address.is_some() && live,
                        cx,
                    ))
                    .child(self.native_button(
                        "line-step",
                        "Next mapped Java line (Ctrl F10)",
                        "native-line",
                        false,
                        self.native.paused,
                        cx,
                    ))
                    .child(self.native_button(
                        "out",
                        "Run back to compiled Java (Alt F11)",
                        "native-return",
                        false,
                        self.native.paused && snapshot.is_some_and(|s| s.method.is_none()),
                        cx,
                    ))
                    .child(self.native_button(
                        "eye",
                        "Follow the live instruction pointer",
                        "native-follow",
                        self.native.follow,
                        true,
                        cx,
                    ))
                    .child(self.native_button(
                        "code",
                        "Instruction bytes",
                        "native-bytes",
                        self.native.show_bytes,
                        true,
                        cx,
                    ))
                    .child(self.native_button(
                        "terminal",
                        &register_tip,
                        "native-registers",
                        self.native.show_registers,
                        true,
                        cx,
                    ))
                    .child(self.native_button(
                        "lock",
                        "Freeze other JVM threads while running; unlock if a call waits for them",
                        "native-thread-lock",
                        self.native.thread_lock,
                        self.native.session.is_some(),
                        cx,
                    )),
            )
            .when(self.native.methods_open, |pane| {
                pane.child(self.native_versions(cx))
            })
            .when(self.native.finished, |pane| {
                pane.child(
                    div()
                        .debug_selector(|| "native-finished".into())
                        .h(px(30.))
                        .flex_shrink_0()
                        .px_2()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(
                            self.icon("stop")
                                .size(px(13.))
                                .text_color(self.theme.color("muted")),
                        )
                        .child(div().flex_1().text_xs().child("Finished (last snapshot)"))
                        .child(self.native_button(
                            "refresh",
                            "Run again (F5)",
                            "native-launch",
                            false,
                            true,
                            cx,
                        )),
                )
            })
            .child(
                div()
                    .h(px(23.))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_2()
                    .text_xs()
                    .text_color(self.theme.color(if live && pc_in_view {
                        "muted"
                    } else {
                        "orange"
                    }))
                    .child(self.icon("out").size(px(11.)))
                    .child(div().flex_1().truncate().child(if !live {
                        "Unloaded (inspection only)".into()
                    } else if pc_in_view {
                        step_text
                    } else {
                        "PC elsewhere".into()
                    })),
            )
            .when(self.native.code.is_empty(), |pane| {
                pane.child(
                    div()
                        .p_3()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(self.native_button(
                            "play",
                            "Start native debugging (F5)",
                            "native-launch",
                            false,
                            self.native.session.is_none(),
                            cx,
                        ))
                        .child(
                            div()
                                .text_xs()
                                .whitespace_normal()
                                .child(self.native.message.clone()),
                        ),
                )
            })
            .child(
                uniform_list(
                    "native-instructions",
                    self.native.code.len(),
                    cx.processor(|s, range: std::ops::Range<usize>, _, cx| {
                        range
                            .filter_map(|i| {
                                s.native
                                    .code
                                    .get(i)
                                    .map(|instruction| s.native_code_row(instruction, cx))
                            })
                            .collect()
                    }),
                )
                .text_size(px(14. * self.text_zoom))
                .track_scroll(self.native.scroll.clone())
                .with_horizontal_sizing_behavior(ListHorizontalSizingBehavior::Unconstrained)
                .on_scroll_wheel(cx.listener(|s, event: &ScrollWheelEvent, _, cx| {
                    if !event.modifiers.control && event.delta.pixel_delta(px(25.)).y != px(0.) {
                        s.native.follow = false;
                        cx.notify();
                    }
                }))
                .flex_1()
                .min_h_0(),
            )
            .when(self.native.show_registers, |pane| {
                pane.when_some(snapshot, |pane, snapshot| {
                    pane.child(
                        div()
                            .id("native-registers")
                            .max_h(px(100.))
                            .flex_shrink_0()
                            .flex()
                            .flex_wrap()
                            .gap_1()
                            .p_1()
                            .overflow_y_scroll()
                            .border_t_1()
                            .border_color(self.theme.color("selection"))
                            .children(
                                snapshot
                                    .registers
                                    .iter()
                                    .map(|(name, value)| self.native_register(name, value)),
                            ),
                    )
                })
            })
            .child(
                div()
                    .h(px(20.))
                    .flex_shrink_0()
                    .px_2()
                    .text_xs()
                    .truncate()
                    .text_color(self.theme.color("muted"))
                    .child(self.native.message.clone()),
            )
    }
}

fn native_assembly_text(text: &str, theme: &Theme) -> StyledText {
    let end = text.find(char::is_whitespace).unwrap_or(text.len());
    let branch = ["call", "ret", "j", "b."]
        .iter()
        .any(|prefix| text.starts_with(prefix));
    StyledText::new(text.to_owned()).with_highlights([(
        0..end,
        HighlightStyle {
            color: Some(theme.color(if branch { "orange" } else { "green" }).into()),
            ..Default::default()
        },
    )])
}

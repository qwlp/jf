//! JVM-aware navigation over the OS debugger, independent of its event transport.
use super::*;
use std::collections::BTreeSet;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Breakpoint {
    pub key: String,
    pub source: Option<String>,
    pub addresses: Vec<u64>,
    pub bound: bool,
    pub note: String,
}
struct Controller {
    catalog: Catalog,
    native: BTreeMap<u64, u64>,
    sources: Vec<String>,
    temporary: BTreeSet<u64>,
    temporary_owners: BTreeMap<u64, u64>,
    latest: Option<Snapshot>,
    method_target: Option<String>,
    gates: BTreeMap<i32, u64>,
    window: CodeWindow,
    last_bindings: Option<Vec<Breakpoint>>,
    decoded_addrs: BTreeMap<u64, Vec<u64>>,
    paused: bool,
    single_instruction: bool,
}
impl Controller {
    fn entries(&self, name: &str) -> Vec<u64> {
        self.catalog
            .versions
            .iter()
            .rev()
            .find(|v| {
                v.live
                    && (v.method.method == name
                        || format!("{}{}", v.method.method, v.method.signature) == name)
            })
            .map(|v| {
                let mut addresses = v
                    .method
                    .mappings
                    .iter()
                    .filter(|m| m.bci >= 0)
                    .map(|m| m.address)
                    .collect::<Vec<_>>();
                if addresses.is_empty() {
                    addresses.push(v.method.address);
                }
                addresses.sort_unstable();
                addresses.dedup();
                addresses.truncate(1);
                addresses
            })
            .unwrap_or_default()
    }
    fn bindings(&self) -> Vec<Breakpoint> {
        let mut result = self
            .native
            .iter()
            .map(|(&address, &id)| {
                let bound = id == 0 || self.catalog.versions.iter().any(|v| v.id == id && v.live);
                Breakpoint {
                    key: format!("{address:#x}"),
                    source: None,
                    addresses: vec![address],
                    bound,
                    note: if bound {
                        "Instruction breakpoint"
                    } else {
                        "Compilation unloaded; breakpoint disabled"
                    }
                    .into(),
                }
            })
            .collect::<Vec<_>>();
        for source in &self.sources {
            let Some((class, line)) = source
                .rsplit_once(':')
                .and_then(|(c, l)| Some((c, l.parse::<usize>().ok()?)))
            else {
                continue;
            };
            let jvm_sig = format!("L{};", class.replace('.', "/"));
            let addresses = self
                .catalog
                .mapped_addresses(|m| m.class == jvm_sig && m.line == line);
            let compiled = self
                .catalog
                .versions
                .iter()
                .any(|v| v.live && v.method.class == jvm_sig);
            result.push(Breakpoint {
                key: source.clone(),
                source: Some(source.clone()),
                bound: !addresses.is_empty(),
                addresses,
                note: if compiled {
                    "No compiled mapping yet; this line may be optimized out or its method may not be compiled"
                } else {
                    "Waiting for this class to compile"
                }
                .into(),
            });
        }
        result
    }
    fn sync(
        &mut self,
        engine: &mut engine::Engine,
        path: &Path,
        events: &Sender<Event>,
    ) -> Result<(), String> {
        if self.catalog.refresh(path)? {
            let _ = events.send(Event::Catalog(self.catalog.clone()));
        }
        self.apply_breakpoints(engine, events)
    }
    fn apply_breakpoints(
        &mut self,
        engine: &mut engine::Engine,
        events: &Sender<Event>,
    ) -> Result<(), String> {
        self.temporary.retain(|address| {
            self.temporary_owners.get(address).is_none_or(|id| {
                *id == 0 || self.catalog.versions.iter().any(|v| v.id == *id && v.live)
            })
        });
        self.temporary_owners
            .retain(|address, _| self.temporary.contains(address));
        let bindings = self.bindings();
        let mut desired = bindings
            .iter()
            .filter(|b| b.bound)
            .flat_map(|b| b.addresses.iter().copied())
            .collect::<BTreeSet<_>>();
        if let Some(name) = &self.method_target {
            self.temporary.extend(self.entries(name));
        }
        for &address in &self.temporary {
            self.temporary_owners
                .entry(address)
                .or_insert_with(|| self.catalog.at(address).map(|v| v.id).unwrap_or(0));
        }
        desired.extend(self.temporary.iter().copied());
        for (&address, &id) in &self.native {
            if id != 0 && !self.catalog.versions.iter().any(|v| v.id == id && v.live) {
                engine.forget(address);
            }
        }
        engine.set_catalog(&self.catalog);
        engine.set_breakpoints(&desired)?;
        if self.last_bindings.as_ref() != Some(&bindings) {
            self.last_bindings = Some(bindings.clone());
            let _ = events.send(Event::Breakpoints(bindings));
        }
        Ok(())
    }
    fn valid_address(&mut self, address: u64) -> bool {
        if let Some(version) = self.catalog.at(address) {
            let vid = version.id;
            if let Some(addrs) = self.decoded_addrs.get(&vid) {
                return addrs.binary_search(&address).is_ok();
            }
            if let Ok(rows) = catalog::saved_instructions(&version.method, Path::new(".")) {
                let addrs: Vec<u64> = rows.iter().map(|i| i.address).collect();
                let found = addrs.binary_search(&address).is_ok();
                self.decoded_addrs.insert(vid, addrs);
                return found;
            }
        }
        self.latest.as_ref().is_some_and(|s| {
            s.instructions.binary_search_by_key(&address, |i| i.address).is_ok()
                && s.method.is_none()
        })
    }
    fn publish(
        &mut self,
        engine: &mut engine::Engine,
        maps: &Path,
        events: &Sender<Event>,
    ) -> Result<(), String> {
        self.sync(engine, maps, events)?;
        let snapshot = engine.snapshot(&self.catalog, &mut self.window)?;
        self.latest = Some(snapshot.clone());
        self.paused = true;
        self.single_instruction = false;
        self.method_target = None;
        self.temporary.clear();
        self.temporary_owners.clear();
        self.apply_breakpoints(engine, events)?;
        let _ = events.send(Event::Stopped(snapshot));
        Ok(())
    }
    fn execute(
        &mut self,
        engine: &mut engine::Engine,
        action: Action,
        maps: &Path,
        workspace: &Path,
        events: &Sender<Event>,
    ) -> Result<(), String> {
        match &action {
            Action::Pause => return engine.pause(),
            Action::ThreadLock(lock) => {
                engine.thread_lock = *lock;
                if !*lock && !self.paused {
                    engine.resume_all()?;
                }
                return Ok(());
            }
            Action::SourceBreakpoints(sources) => {
                self.sources = sources.clone();
                if self.paused {
                    self.sync(engine, maps, events)?;
                }
                return Ok(());
            }
            _ => {}
        }
        if !self.paused {
            return Err("Pause the target before changing native execution".into());
        }
        self.sync(engine, maps, events)?;
        if matches!(
            &action,
            Action::Continue
                | Action::Step
                | Action::Next
                | Action::RunTo(_)
                | Action::NextLine
                | Action::ReturnToJava
                | Action::RunToMethod(_)
        ) {
            self.temporary.clear();
            self.temporary_owners.clear();
            self.method_target = None;
        }
        match action {
            Action::Refresh => {
                let _ = events.send(Event::Catalog(self.catalog.clone()));
                return self.publish(engine, maps, events);
            }
            Action::Inspect(id) => {
                let version = self
                    .catalog
                    .versions
                    .iter()
                    .find(|v| v.id == id)
                    .ok_or("Compilation version not found")?
                    .clone();
                let instructions = catalog::saved_instructions(&version.method, workspace)?;
                let _ = events.send(Event::Listing {
                    version,
                    instructions,
                });
                return Ok(());
            }
            Action::SourceBreakpoints(sources) => {
                self.sources = sources;
                return self.sync(engine, maps, events);
            }
            Action::ToggleBreakpoint(address) => {
                if self.native.remove(&address).is_none() {
                    if !self.valid_address(address) {
                        return Err("This instruction is not in live code".into());
                    }
                    self.native
                        .insert(address, self.catalog.at(address).map(|v| v.id).unwrap_or(0));
                }
                return self.sync(engine, maps, events);
            }
            Action::RunTo(address) => {
                if !self.valid_address(address) {
                    return Err(
                        "Cannot run to an unloaded compilation or invalid instruction boundary"
                            .into(),
                    );
                }
                if engine.pc()? == address {
                    let _ = events.send(Event::Notice("Already at this instruction".into()));
                    return Ok(());
                }
                self.temporary = BTreeSet::from([address]);
            }
            Action::RunToMethod(name) => {
                if name.is_empty() || name.contains(['\n', '\r', ' ']) {
                    return Err("Enter a method name, optionally followed by its descriptor".into());
                }
                self.method_target = Some(name);
                self.temporary.clear();
            }
            Action::NextLine => {
                let current = self
                    .latest
                    .as_ref()
                    .and_then(|s| s.method.as_ref()?.location(s.pc))
                    .cloned();
                self.temporary = self
                    .catalog
                    .mapped_addresses(|m| {
                        m.line > 0
                            && current.as_ref().is_none_or(|old| {
                                m.class != old.class
                                    || m.method != old.method
                                    || m.signature != old.signature
                                    || m.line != old.line
                            })
                    })
                    .into_iter()
                    .collect();
                if self.temporary.is_empty() {
                    return Err("No other live mapped Java source lines are available".into());
                }
            }
            Action::ReturnToJava => {
                self.temporary = self
                    .catalog
                    .mapped_addresses(|_| true)
                    .into_iter()
                    .collect();
                if self.temporary.is_empty() {
                    return Err("No live compiled Java locations are available".into());
                }
                if self.latest.as_ref().is_some_and(|s| s.method.is_some()) {
                    return Err(
                        "Execution is already in compiled Java code; use next mapped line".into(),
                    );
                }
            }
            Action::Next => {
                let pc = engine.pc()?;
                let bytes = engine.bytes(pc, 15)?;
                let mut decoder =
                    iced_x86::Decoder::with_ip(64, &bytes, pc, iced_x86::DecoderOptions::NONE);
                let instruction = decoder.decode();
                if matches!(
                    instruction.flow_control(),
                    iced_x86::FlowControl::Call | iced_x86::FlowControl::IndirectCall
                ) {
                    self.temporary = BTreeSet::from([instruction.next_ip()]);
                } else {
                    self.sync(engine, maps, events)?;
                    self.single_instruction = true;
                    engine.resume(true)?;
                    if engine.is_stopped() {
                        return self.publish(engine, maps, events);
                    }
                    self.paused = false;
                    let _ = events.send(Event::Running);
                    return Ok(());
                }
            }
            Action::Step => {
                self.single_instruction = true;
                engine.resume(true)?;
                if engine.is_stopped() {
                    return self.publish(engine, maps, events);
                }
                self.paused = false;
                let _ = events.send(Event::Running);
                return Ok(());
            }
            Action::Continue => {
                self.temporary.clear();
                self.method_target = None;
            }
            _ => return Ok(()),
        }
        self.sync(engine, maps, events)?;
        engine.resume(false)?;
        self.paused = false;
        let _ = events.send(Event::Running);
        Ok(())
    }
}

pub(super) fn run(
    mut engine: engine::Engine,
    work: Receiver<Message>,
    events: &Sender<Event>,
    maps: &Path,
    workspace: &Path,
    sources: Vec<String>,
    method: String,
) -> Result<(), String> {
    let mut control = Controller {
        catalog: Catalog::default(),
        native: BTreeMap::new(),
        sources,
        temporary: BTreeSet::new(),
        temporary_owners: BTreeMap::new(),
        latest: None,
        method_target: Some(if method.is_empty() {
            "main".into()
        } else {
            method
        }),
        gates: BTreeMap::new(),
        window: CodeWindow::default(),
        last_bindings: None,
        decoded_addrs: BTreeMap::new(),
        paused: false,
        single_instruction: false,
    };
    engine.resume(false)?;
    let _ = events.send(Event::Running);
    let mut idle_polls: u32 = 0;
    loop {
        let message = if control.paused {
            idle_polls = 0;
            work.recv().ok()
        } else {
            let timeout = match idle_polls {
                0..=10 => Duration::from_micros(200),
                11..=40 => Duration::from_millis(1),
                _ => Duration::from_millis(4),
            };
            work.recv_timeout(timeout).ok()
        };
        if let Some(Message::Command(action)) = message {
            idle_polls = 0;
            if matches!(action, Action::Quit) {
                return Ok(());
            }
            if let Err(error) = control.execute(&mut engine, action, maps, workspace, events) {
                if engine.is_stopped() {
                    control.paused = true;
                    if let Some(snapshot) = &control.latest {
                        let _ = events.send(Event::Stopped(snapshot.clone()));
                    }
                }
                let _ = events.send(Event::Notice(error));
            }
        }
        if control.paused {
            continue;
        }
        match engine.poll()? {
            Some(engine::Event::Exit(code)) => {
                if code != 0 {
                    return Err(format!(
                        "Native target exited with code {code} (see Output)"
                    ));
                }
                let _ = events.send(Event::Exited);
                if let Some(name) = control.method_target {
                    let _ = events.send(Event::Notice(format!(
                        "Method {name} was not reached before exit"
                    )));
                }
                return Ok(());
            }
            Some(engine::Event::Stop(stop)) => {
                idle_polls = 0;
                control.sync(&mut engine, maps, events)?;
                let sequence = control.catalog.gates.get(&stop.tid).copied().unwrap_or(0);
                let gate = stop.reason == "agent-or-signal"
                    && sequence > control.gates.get(&stop.tid).copied().unwrap_or(0);
                if gate {
                    control.gates.insert(stop.tid, sequence);
                    if engine.user_pause {
                        engine.user_pause = false;
                        engine.stop.reason = "paused";
                        control.publish(&mut engine, maps, events)?;
                    } else if control.single_instruction {
                        control.publish(&mut engine, maps, events)?;
                    } else {
                        engine.resume(false)?;
                    }
                } else {
                    control.publish(&mut engine, maps, events)?;
                }
            }
            None => {
                idle_polls = idle_polls.saturating_add(1);
            }
        }
    }
}

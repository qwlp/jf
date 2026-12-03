//! In-process Linux/x64 process control. Inspired by RAD Debugger's separation
//! of the OS debug layer from code navigation; this implementation is Rust.
use super::*;
use iced_x86::{Decoder, DecoderOptions, Formatter, IntelFormatter};
use std::{
    collections::BTreeSet,
    os::unix::{fs::FileExt, process::CommandExt},
};

pub fn decode(bytes: &[u8], start: u64, method: Option<&CompiledMethod>) -> Vec<Instruction> {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut decoder = Decoder::with_ip(64, bytes, start, DecoderOptions::NONE);
    let mut formatter = IntelFormatter::new();
    formatter.options_mut().set_hex_prefix("0x");
    formatter.options_mut().set_hex_suffix("");
    formatter.options_mut().set_uppercase_hex(false);
    let mut rows = Vec::with_capacity(bytes.len() / 3 + 1);
    while decoder.can_decode() {
        let instruction = decoder.decode();
        if instruction.is_invalid() {
            break;
        }
        let offset = (instruction.ip() - start) as usize;
        let slice = &bytes[offset..offset + instruction.len()];
        let mut hex_bytes = String::with_capacity(slice.len() * 3);
        for (idx, &b) in slice.iter().enumerate() {
            if idx > 0 {
                hex_bytes.push(' ');
            }
            hex_bytes.push(HEX[(b >> 4) as usize] as char);
            hex_bytes.push(HEX[(b & 0x0f) as usize] as char);
        }
        let mut text = String::new();
        formatter.format(&instruction, &mut text);
        rows.push(Instruction {
            address: instruction.ip(),
            bytes: hex_bytes,
            text,
            location: method.and_then(|m| m.location(instruction.ip())).cloned(),
        });
    }
    rows
}
fn trace(
    request: libc::c_uint,
    tid: i32,
    address: usize,
    data: usize,
) -> Result<libc::c_long, String> {
    let result = unsafe {
        libc::ptrace(
            request,
            tid,
            address as *mut libc::c_void,
            data as *mut libc::c_void,
        )
    };
    if result == -1 {
        Err(format!(
            "ptrace({request}, thread {tid}): {}",
            std::io::Error::last_os_error()
        ))
    } else {
        Ok(result)
    }
}
#[derive(Default)]
struct Thread {
    stopped: bool,
    signal: i32,
    code: i32,
}
#[derive(Clone, Debug)]
pub struct Stop {
    pub tid: i32,
    pub reason: &'static str,
}
pub enum Event {
    Stop(Stop),
    Exit(i32),
}
struct Patch {
    byte: u8,
    armed: bool,
    version: Option<u64>,
}
pub struct Engine {
    child: Child,
    memory: fs::File,
    threads: BTreeMap<i32, Thread>,
    interrupts: BTreeSet<i32>,
    patches: BTreeMap<u64, Patch>,
    selected: i32,
    stepping: Option<i32>,
    pub thread_lock: bool,
    pub stop: Stop,
    exited: bool,
    pub user_pause: bool,
    versions: Vec<(u64, u64, u64)>,
}
impl Engine {
    pub fn launch(
        command: &mut Command,
        events: &Sender<super::Event>,
        _maps: &Path,
    ) -> Result<Self, String> {
        if std::env::consts::OS != "linux" || std::env::consts::ARCH != "x86_64" {
            return Err("The built-in native debugger requires Linux x86-64".into());
        }
        unsafe {
            command.pre_exec(|| {
                if libc::ptrace(
                    libc::PTRACE_TRACEME,
                    0,
                    std::ptr::null_mut::<libc::c_void>(),
                    std::ptr::null_mut::<libc::c_void>(),
                ) == -1
                {
                    return Err(std::io::Error::last_os_error());
                }
                Ok(())
            });
        }
        let mut child = command
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| format!("Cannot launch target: {e}"))?;
        let pid = child.id() as i32;
        for mut stream in [
            Box::new(child.stdout.take().unwrap()) as Box<dyn std::io::Read + Send>,
            Box::new(child.stderr.take().unwrap()),
        ] {
            let events = events.clone();
            thread::spawn(move || {
                let mut bytes = [0; 4096];
                loop {
                    match std::io::Read::read(&mut stream, &mut bytes) {
                        Ok(0) | Err(_) => break,
                        Ok(n) => {
                            if events
                                .send(super::Event::Log(
                                    String::from_utf8_lossy(&bytes[..n]).into_owned(),
                                ))
                                .is_err()
                            {
                                break;
                            }
                        }
                    }
                }
            });
        }
        let mut status = 0;
        if unsafe { libc::waitpid(pid, &mut status, 0) } != pid || !libc::WIFSTOPPED(status) {
            let _ = child.kill();
            return Err("Target failed to enter its initial tracing stop".into());
        }
        trace(
            libc::PTRACE_SETOPTIONS,
            pid,
            0,
            (libc::PTRACE_O_TRACECLONE | libc::PTRACE_O_TRACEEXEC | libc::PTRACE_O_EXITKILL)
                as usize,
        )?;
        let memory = fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(format!("/proc/{pid}/mem"))
            .map_err(|e| e.to_string())?;
        Ok(Self {
            child,
            memory,
            threads: BTreeMap::from([(
                pid,
                Thread {
                    stopped: true,
                    ..Default::default()
                },
            )]),
            interrupts: BTreeSet::new(),
            patches: BTreeMap::new(),
            selected: pid,
            stepping: None,
            thread_lock: false,
            stop: Stop {
                tid: pid,
                reason: "startup",
            },
            exited: false,
            user_pause: false,
            versions: Vec::new(),
        })
    }
    pub fn regs(&self, tid: i32) -> Result<libc::user_regs_struct, String> {
        let mut registers = unsafe { std::mem::zeroed::<libc::user_regs_struct>() };
        trace(
            libc::PTRACE_GETREGS,
            tid,
            0,
            &mut registers as *mut _ as usize,
        )?;
        Ok(registers)
    }
    fn set_regs(&self, tid: i32, registers: &libc::user_regs_struct) -> Result<(), String> {
        trace(libc::PTRACE_SETREGS, tid, 0, registers as *const _ as usize)?;
        Ok(())
    }
    pub fn pc(&self) -> Result<u64, String> {
        Ok(self.regs(self.selected)?.rip)
    }
    pub fn bytes(&self, address: u64, count: usize) -> Result<Vec<u8>, String> {
        let mut bytes = vec![0; count];
        let n = self
            .memory
            .read_at(&mut bytes, address)
            .map_err(|e| format!("Cannot read {address:#x}: {e}"))?;
        bytes.truncate(n);
        if n == 0 {
            return Err(format!("No readable memory at {address:#x}"));
        }
        Ok(bytes)
    }
    fn read_byte(&self, address: u64) -> Result<u8, String> {
        let mut byte = [0u8; 1];
        let n = self
            .memory
            .read_at(&mut byte, address)
            .map_err(|e| format!("Cannot read {address:#x}: {e}"))?;
        if n == 0 {
            return Err(format!("No readable memory at {address:#x}"));
        }
        Ok(byte[0])
    }
    fn write_byte(&self, address: u64, byte: u8) -> Result<(), String> {
        self.memory
            .write_all_at(&[byte], address)
            .map_err(|e| format!("Cannot patch {address:#x}: {e}"))
    }
    pub fn set_breakpoints(&mut self, addresses: &BTreeSet<u64>) -> Result<(), String> {
        let removed = self
            .patches
            .keys()
            .filter(|a| !addresses.contains(a))
            .copied()
            .collect::<Vec<_>>();
        for address in removed {
            if let Some(patch) = self.patches.remove(&address) {
                if patch.armed {
                    self.write_byte(address, patch.byte)?;
                }
            }
        }
        for &address in addresses {
            if !self.patches.contains_key(&address) {
                self.patches.insert(
                    address,
                    Patch {
                        byte: self.read_byte(address)?,
                        armed: false,
                        version: self
                            .versions
                            .iter()
                            .find(|(_, start, end)| address >= *start && address < *end)
                            .map(|(id, _, _)| *id),
                    },
                );
            }
        }
        Ok(())
    }
    pub fn forget(&mut self, address: u64) {
        self.patches.remove(&address);
    }
    fn arm(&mut self) -> Result<(), String> {
        for (&address, patch) in &mut self.patches {
            if !patch.armed {
                self.memory
                    .write_all_at(&[0xcc], address)
                    .map_err(|e| e.to_string())?;
                patch.armed = true;
            }
        }
        Ok(())
    }
    fn normalize(&mut self) -> Result<(), String> {
        // Rewind every simultaneous owned INT3 hit, not just the selected thread.
        for (&tid, state) in &self.threads {
            if state.code == libc::TRAP_TRACE || state.signal != libc::SIGTRAP {
                continue;
            }
            let mut regs = self.regs(tid)?;
            if self
                .patches
                .get(&regs.rip.saturating_sub(1))
                .is_some_and(|p| p.armed)
            {
                regs.rip -= 1;
                self.set_regs(tid, &regs)?;
            }
        }
        for (&address, patch) in &mut self.patches {
            if patch.armed {
                let mut current = [0];
                if self.memory.read_at(&mut current, address).is_ok() && current[0] == 0xcc {
                    self.memory
                        .write_all_at(&[patch.byte], address)
                        .map_err(|e| e.to_string())?;
                }
                patch.armed = false;
            }
        }
        for state in self.threads.values_mut() {
            if state.signal == libc::SIGTRAP
                || state.signal == libc::SIGURG
                || state.signal == libc::SIGSTOP
            {
                state.signal = 0;
            }
        }
        Ok(())
    }
    fn resume_thread(&mut self, tid: i32, step: bool) -> Result<(), String> {
        let Some(state) = self.threads.get_mut(&tid) else {
            return Ok(());
        };
        if !state.stopped {
            return Ok(());
        }
        trace(
            if step {
                libc::PTRACE_SINGLESTEP
            } else {
                libc::PTRACE_CONT
            },
            tid,
            0,
            state.signal as usize,
        )?;
        state.stopped = false;
        state.signal = 0;
        state.code = 0;
        Ok(())
    }
    pub(super) fn resume_all(&mut self) -> Result<(), String> {
        for tid in self.threads.keys().copied().collect::<Vec<_>>() {
            if !self.thread_lock || tid == self.selected {
                self.resume_thread(tid, false)?;
            }
        }
        Ok(())
    }
    pub fn resume(&mut self, step: bool) -> Result<(), String> {
        let pc = self.pc()?;
        // When resuming at an installed breakpoint, execute the original instruction
        // with siblings stopped before rearming it. This avoids repeat traps.
        if self.patches.contains_key(&pc) {
            self.stepping = Some(self.selected);
            self.resume_thread(self.selected, true)?;
            let deadline = Instant::now() + Duration::from_secs(3);
            loop {
                if let Some(event) = self.poll()? {
                    match event {
                        Event::Exit(_) => {
                            return Err("Target exited while advancing a breakpoint".into());
                        }
                        Event::Stop(stop) => {
                            self.stop = stop;
                            break;
                        }
                    }
                }
                if Instant::now() > deadline {
                    self.pause()?;
                    return Err(
                        "Instruction is waiting for another JVM thread; unlock threads and resume"
                            .into(),
                    );
                }
                thread::sleep(Duration::from_micros(100));
            }
            if step {
                return Ok(());
            }
        }
        self.arm()?;
        if step {
            self.stepping = Some(self.selected);
            self.resume_thread(self.selected, true)?;
        } else {
            self.stepping = None;
            self.resume_all()?;
        }
        Ok(())
    }
    pub fn is_stopped(&self) -> bool {
        self.threads.get(&self.selected).is_some_and(|t| t.stopped)
    }
    pub fn set_catalog(&mut self, catalog: &Catalog) {
        self.versions = catalog
            .versions
            .iter()
            .filter(|v| v.live)
            .map(|v| (v.id, v.method.address, v.method.address + v.method.size))
            .collect();
        self.patches.retain(|_, patch| {
            patch
                .version
                .is_none_or(|id| self.versions.iter().any(|(vid, _, _)| *vid == id))
        });
    }
    pub fn pause(&mut self) -> Result<(), String> {
        self.user_pause = true;
        let tid = if self.threads.contains_key(&self.selected) {
            self.selected
        } else {
            *self
                .threads
                .keys()
                .next()
                .ok_or("Target has no live threads")?
        };
        if self.threads.get(&tid).is_some_and(|t| !t.stopped) && self.interrupts.insert(tid) {
            unsafe {
                libc::syscall(libc::SYS_tgkill, self.child.id() as i32, tid, libc::SIGURG);
            }
        }
        Ok(())
    }
    fn interrupt_all(&mut self) -> Result<(), String> {
        let pid = self.child.id() as i32;
        for (&tid, state) in &self.threads {
            if !state.stopped && self.interrupts.insert(tid) {
                unsafe {
                    libc::syscall(libc::SYS_tgkill, pid, tid, libc::SIGURG);
                }
            }
        }
        Ok(())
    }
    fn wait(&mut self) -> Result<Option<(i32, i32)>, String> {
        let mut status = 0;
        let tid = unsafe {
            libc::waitpid(
                -1,
                &mut status,
                libc::__WALL | libc::__WNOTHREAD | libc::WNOHANG,
            )
        };
        if tid > 0 {
            Ok(Some((tid, status)))
        } else if tid == 0 || std::io::Error::last_os_error().raw_os_error() == Some(libc::EINTR) {
            Ok(None)
        } else if std::io::Error::last_os_error().raw_os_error() == Some(libc::ECHILD) {
            Ok(None)
        } else {
            Err(std::io::Error::last_os_error().to_string())
        }
    }
    fn status(&mut self, tid: i32, status: i32) -> Result<Option<Stop>, String> {
        if libc::WIFEXITED(status) || libc::WIFSIGNALED(status) {
            self.threads.remove(&tid);
            self.interrupts.remove(&tid);
            return Ok(None);
        }
        if !libc::WIFSTOPPED(status) {
            return Ok(None);
        }
        let signal = libc::WSTOPSIG(status);
        let event = status >> 16;
        let mut code = 0;
        let mut info = unsafe { std::mem::zeroed::<libc::siginfo_t>() };
        if trace(
            libc::PTRACE_GETSIGINFO,
            tid,
            0,
            &mut info as *mut _ as usize,
        )
        .is_ok()
        {
            code = info.si_code;
        }
        self.threads.insert(
            tid,
            Thread {
                stopped: true,
                signal,
                code,
            },
        );
        if event == libc::PTRACE_EVENT_CLONE {
            let mut child = 0usize;
            trace(
                libc::PTRACE_GETEVENTMSG,
                tid,
                0,
                &mut child as *mut _ as usize,
            )?;
            self.threads.entry(child as i32).or_default();
            self.threads.get_mut(&tid).unwrap().signal = 0;
            return Ok(None);
        }
        if event != 0 || signal == libc::SIGSTOP {
            self.threads.get_mut(&tid).unwrap().signal = 0;
            return Ok(None);
        }
        if signal == libc::SIGURG && self.interrupts.remove(&tid) {
            self.threads.get_mut(&tid).unwrap().signal = 0;
            if self.user_pause {
                self.user_pause = false;
                return Ok(Some(Stop {
                    tid,
                    reason: "paused",
                }));
            }
            return Ok(None);
        }
        if signal == libc::SIGTRAP {
            return Ok(Some(Stop {
                tid,
                reason: if code == libc::TRAP_TRACE {
                    "instruction"
                } else if code <= 0 {
                    "agent-or-signal"
                } else {
                    "breakpoint"
                },
            }));
        }
        if matches!(
            signal,
            libc::SIGSEGV
                | libc::SIGBUS
                | libc::SIGFPE
                | libc::SIGCHLD
                | libc::SIGURG
                | libc::SIGSTOP
        ) {
            return Ok(None);
        }
        Ok(Some(Stop {
            tid,
            reason: "signal-received",
        }))
    }
    pub fn poll(&mut self) -> Result<Option<Event>, String> {
        let Some((tid, status)) = self.wait()? else {
            return Ok(None);
        };
        if tid == self.child.id() as i32 && (libc::WIFEXITED(status) || libc::WIFSIGNALED(status)) {
            self.exited = true;
            return Ok(Some(Event::Exit(if libc::WIFEXITED(status) {
                libc::WEXITSTATUS(status)
            } else {
                128 + libc::WTERMSIG(status)
            })));
        }
        let primary = self.status(tid, status)?;
        let Some(stop) = primary else {
            if self.threads.get(&tid).is_some_and(|t| t.stopped) {
                self.resume_thread(tid, self.stepping == Some(tid))?;
            }
            return Ok(None);
        };
        self.selected = stop.tid;
        self.interrupt_all()?;
        let deadline = Instant::now() + Duration::from_secs(3);
        while self.threads.values().any(|t| !t.stopped) {
            if let Some((tid, status)) = self.wait()? {
                let _ = self.status(tid, status)?;
            } else {
                thread::sleep(Duration::from_micros(100));
            }
            if Instant::now() > deadline {
                return Err("Timed out suspending JVM threads".into());
            }
        }
        self.normalize()?;
        self.stepping = None;
        self.stop = stop.clone();
        Ok(Some(Event::Stop(stop)))
    }
    pub fn snapshot(
        &mut self,
        catalog: &Catalog,
        window: &mut CodeWindow,
    ) -> Result<Snapshot, String> {
        let regs = self.regs(self.selected)?;
        let pc = regs.rip;
        let version = catalog.at(pc);
        let method = version.map(|v| v.method.clone());
        let (start, end) = window.range(pc, method.as_ref());
        let version_id = version.map(|v| v.id);
        let instructions = if version_id.is_some()
            && window.version_id == version_id
            && window.start == start
            && window.end == end
            && window.instructions.binary_search(&pc).is_ok()
        {
            window.cached_instructions.clone()
        } else {
            let bytes = self.bytes(start, (end - start) as usize)?;
            let decoded = decode(&bytes, start, method.as_ref());
            if decoded.binary_search_by_key(&pc, |i| i.address).is_err() {
                return Err(format!("No instruction boundary at {pc:#x}"));
            }
            *window = CodeWindow {
                start,
                end,
                version_id,
                instructions: decoded.iter().map(|i| i.address).collect(),
                cached_instructions: decoded.clone(),
            };
            decoded
        };
        let registers = [
            ("rax", regs.rax),
            ("rbx", regs.rbx),
            ("rcx", regs.rcx),
            ("rdx", regs.rdx),
            ("rsi", regs.rsi),
            ("rdi", regs.rdi),
            ("rbp", regs.rbp),
            ("rsp", regs.rsp),
            ("rip", regs.rip),
            ("eflags", regs.eflags),
            ("r8", regs.r8),
            ("r9", regs.r9),
            ("r10", regs.r10),
            ("r11", regs.r11),
            ("r12", regs.r12),
            ("r13", regs.r13),
            ("r14", regs.r14),
            ("r15", regs.r15),
        ]
        .into_iter()
        .map(|(n, v)| (n.into(), format!("{v:#x}")))
        .collect();
        Ok(Snapshot {
            pc,
            thread: self.selected.to_string(),
            reason: self.stop.reason.into(),
            method,
            instructions,
            registers,
        })
    }
}
impl Drop for Engine {
    fn drop(&mut self) {
        if !self.exited {
            let _ = self.child.kill();
        }
        for _ in 0..1000 {
            let mut status = 0;
            let tid = unsafe {
                libc::waitpid(
                    -1,
                    &mut status,
                    libc::__WALL | libc::__WNOTHREAD | libc::WNOHANG,
                )
            };
            if tid < 0 {
                break;
            }
            if tid > 0 && libc::WIFSTOPPED(status) {
                let _ = trace(libc::PTRACE_CONT, tid, 0, libc::SIGKILL as usize);
            }
            if tid == 0 {
                thread::sleep(Duration::from_millis(1));
            }
        }
    }
}

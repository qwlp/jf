//! Linux/x64 HotSpot JIT debugging with an in-process ptrace backend.
mod catalog;
mod control;
mod engine;
pub use catalog::{Catalog, Version};
mod view;
use serde::Deserialize;
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{
        atomic::{AtomicU64, Ordering},
        mpsc::{self, Receiver, Sender},
    },
    thread,
    time::{Duration, Instant},
};
pub use view::View;

#[derive(Clone, Debug, Deserialize)]
pub struct Mapping {
    pub address: u64,
    pub bci: i64,
    pub line: usize,
    #[serde(rename = "class")]
    pub class: String,
    pub method: String,
    pub signature: String,
}
impl Mapping {
    pub fn class_name(&self) -> String {
        class_name(&self.class)
    }
}
fn class_name(signature: &str) -> String {
    signature
        .trim_start_matches('L')
        .trim_end_matches(';')
        .replace('/', ".")
}
#[derive(Clone, Debug, Deserialize)]
pub struct CompiledMethod {
    pub address: u64,
    pub size: u64,
    #[serde(rename = "class")]
    pub class: String,
    pub method: String,
    pub signature: String,
    pub mappings: Vec<Mapping>,
    #[serde(default)]
    pub code: String,
}
impl CompiledMethod {
    fn contains(&self, address: u64) -> bool {
        address >= self.address && address - self.address < self.size
    }
    pub fn location(&self, address: u64) -> Option<&Mapping> {
        if !self.contains(address) || self.mappings.is_empty() {
            return None;
        }
        let idx = self.mappings.partition_point(|m| m.address <= address);
        idx.checked_sub(1).map(|i| &self.mappings[i])
    }
    pub fn label(&self) -> String {
        format!(
            "{}::{}{}",
            class_name(&self.class),
            self.method,
            self.signature
        )
    }
}
#[derive(Clone, Debug)]
pub struct Instruction {
    pub address: u64,
    pub bytes: String,
    pub text: String,
    pub location: Option<Mapping>,
}
#[derive(Clone, Debug)]
pub struct Snapshot {
    pub pc: u64,
    pub thread: String,
    pub reason: String,
    pub method: Option<CompiledMethod>,
    pub instructions: Vec<Instruction>,
    pub registers: Vec<(String, String)>,
}
pub enum Event {
    Log(String),
    Catalog(Catalog),
    Breakpoints(Vec<control::Breakpoint>),
    Listing {
        version: Version,
        instructions: Vec<Instruction>,
    },
    Notice(String),
    Stopped(Snapshot),
    Running,
    Exited,
    Failed(String),
}
#[derive(Clone, Debug)]
pub enum Action {
    Continue,
    Step,
    Next,
    Pause,
    Refresh,
    ToggleBreakpoint(u64),
    RunTo(u64),
    NextLine,
    ReturnToJava,
    Inspect(u64),
    RunToMethod(String),
    SourceBreakpoints(Vec<String>),
    ThreadLock(bool),
    Quit,
}
enum Message {
    Command(Action),
}
pub struct Session {
    tx: Sender<Message>,
    pub rx: Receiver<Event>,
}
impl Session {
    #[cfg(test)]
    pub fn start(classpath: String, class: String) -> Self {
        Self::start_options(classpath, class, Vec::new(), "main".into(), Vec::new())
    }
    pub fn start_options(
        classpath: String,
        class: String,
        breakpoints: Vec<String>,
        method: String,
        program_args: Vec<String>,
    ) -> Self {
        let (tx, work) = mpsc::channel();
        let (events, rx) = mpsc::channel();
        let output = tx.clone();
        thread::spawn(move || {
            let result = run(
                classpath,
                class,
                output,
                work,
                &events,
                breakpoints,
                method,
                program_args,
            );
            if let Err(e) = result {
                let _ = events.send(Event::Failed(e));
            }
        });
        Self { tx, rx }
    }
    pub fn send(&self, action: Action) {
        let _ = self.tx.send(Message::Command(action));
    }
}
impl Drop for Session {
    fn drop(&mut self) {
        self.send(Action::Quit);
    }
}

fn native_cache_key(parts: &[&[u8]]) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    for part in parts {
        for &b in *part {
            h ^= b as u64;
            h = h.wrapping_mul(0x100000001b3);
        }
        h ^= 0xff;
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}

fn native_cache_dir() -> PathBuf {
    if let Some(xdg) = std::env::var_os("XDG_CACHE_HOME").filter(|v| !v.is_empty()) {
        return PathBuf::from(xdg).join("jf/native");
    }
    if let Some(home) = std::env::var_os("HOME").filter(|v| !v.is_empty()) {
        return PathBuf::from(home).join(".cache/jf/native");
    }
    std::env::temp_dir().join("jf-native-cache")
}

struct Workspace(PathBuf);
impl Workspace {
    fn new() -> Result<Self, String> {
        use std::os::unix::fs::DirBuilderExt;
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "jf-native-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        fs::DirBuilder::new()
            .mode(0o700)
            .create(&path)
            .map_err(|e| e.to_string())?;
        Ok(Self(path))
    }
    fn agent(&self, java: &Path) -> Result<PathBuf, String> {
        const AGENT_SRC: &str = include_str!("../../native/jit_agent.c");
        let home = java
            .parent()
            .and_then(Path::parent)
            .ok_or("Cannot locate JDK")?;
        let include = home.join("include");
        if !include.join("jvmti.h").exists() {
            return Err(format!(
                "Native debugging needs a full JDK with JVMTI headers: {}",
                include.display()
            ));
        }
        let key = native_cache_key(&[home.to_string_lossy().as_bytes(), AGENT_SRC.as_bytes()]);
        let cache_dir = native_cache_dir().join(format!("agent-{key:016x}"));
        let cached_lib = cache_dir.join("libjf_jit.so");
        if cached_lib.is_file() {
            return Ok(cached_lib);
        }
        let source = self.0.join("jit_agent.c");
        let library = self.0.join("libjf_jit.so");
        fs::write(&source, AGENT_SRC).map_err(|e| e.to_string())?;
        let result = Command::new("cc")
            .args(["-shared", "-fPIC", "-O2", "-Wall", "-Wextra"])
            .arg("-I")
            .arg(&include)
            .arg("-I")
            .arg(include.join("linux"))
            .arg(&source)
            .arg("-o")
            .arg(&library)
            .output()
            .map_err(|e| format!("Cannot build JVMTI agent (requires cc): {e}"))?;
        if !result.status.success() {
            return Err(format!(
                "JVMTI agent build failed: {}",
                String::from_utf8_lossy(&result.stderr)
            ));
        }
        if fs::create_dir_all(&cache_dir).is_ok() {
            let tmp = cache_dir.join(format!("libjf_jit.so.tmp-{}", std::process::id()));
            if fs::copy(&library, &tmp).is_ok() && fs::rename(&tmp, &cached_lib).is_ok() {
                return Ok(cached_lib);
            }
            let _ = fs::remove_file(&tmp);
        }
        Ok(library)
    }
    fn bootstrap(&self, java: &Path) -> Result<PathBuf, String> {
        const JIT_AGENT_SRC: &str = include_str!("../../native/JfJitAgent.java");
        const GATE_SRC: &str = include_str!("../../native/JfNativeGate.java");
        let key = native_cache_key(&[
            java.to_string_lossy().as_bytes(),
            JIT_AGENT_SRC.as_bytes(),
            GATE_SRC.as_bytes(),
        ]);
        let cache_dir = native_cache_dir().join(format!("boot-{key:016x}"));
        let cached_jar = cache_dir.join("jf-native.jar");
        if cached_jar.is_file() {
            return Ok(cached_jar);
        }
        let classes = self.0.join("classes");
        fs::create_dir(&classes).map_err(|e| e.to_string())?;
        let source = self.0.join("JfJitAgent.java");
        let gate = self.0.join("JfNativeGate.java");
        fs::write(&source, JIT_AGENT_SRC).map_err(|e| e.to_string())?;
        fs::write(&gate, GATE_SRC).map_err(|e| e.to_string())?;
        let result = Command::new(java.with_file_name("javac"))
            .args(["-d"])
            .arg(&classes)
            .arg(source)
            .arg(gate)
            .output()
            .map_err(|e| format!("Cannot compile native bootstrap: {e}"))?;
        if !result.status.success() {
            return Err(format!(
                "Native bootstrap compile failed: {}",
                String::from_utf8_lossy(&result.stderr)
            ));
        }
        let manifest = self.0.join("MANIFEST.MF");
        fs::write(
            &manifest,
            "Manifest-Version: 1.0\nPremain-Class: JfJitAgent\n\n",
        )
        .map_err(|e| e.to_string())?;
        let jar = self.0.join("jf-native.jar");
        let result = Command::new(java.with_file_name("jar"))
            .args(["--create", "--file"])
            .arg(&jar)
            .arg("--manifest")
            .arg(manifest)
            .arg("-C")
            .arg(classes)
            .arg(".")
            .output()
            .map_err(|e| e.to_string())?;
        if !result.status.success() {
            return Err(format!(
                "Native bootstrap packaging failed: {}",
                String::from_utf8_lossy(&result.stderr)
            ));
        }
        if fs::create_dir_all(&cache_dir).is_ok() {
            let tmp = cache_dir.join(format!("jf-native.jar.tmp-{}", std::process::id()));
            if fs::copy(&jar, &tmp).is_ok() && fs::rename(&tmp, &cached_jar).is_ok() {
                return Ok(cached_jar);
            }
            let _ = fs::remove_file(&tmp);
        }
        Ok(jar)
    }
}
impl Drop for Workspace {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
#[cfg(test)]
fn java_binary() -> Result<PathBuf, String> {
    Ok(crate::jdk::select(".", "", 24)?.tool("java"))
}

/// Keep a disassembly's instruction boundaries stable while the PC stays inside it.
#[derive(Default)]
struct CodeWindow {
    start: u64,
    end: u64,
    version_id: Option<u64>,
    cached_instructions: Vec<Instruction>,
    instructions: Vec<u64>,
}
impl CodeWindow {
    fn range(&self, pc: u64, method: Option<&CompiledMethod>) -> (u64, u64) {
        if let Some(method) = method {
            return (method.address, method.address + method.size);
        }
        if self.instructions.binary_search(&pc).is_ok() {
            (self.start, self.end)
        } else {
            (pc, pc.saturating_add(256))
        }
    }
}

fn run(
    classpath: String,
    class: String,
    _tx: Sender<Message>,
    work: Receiver<Message>,
    events: &Sender<Event>,
    source_breakpoints: Vec<String>,
    initial_method: String,
    program_args: Vec<String>,
) -> Result<(), String> {
    if class.is_empty() || class.contains(['\n', '\r', '/', ';', '*', ',', ' ']) {
        return Err("Native launch needs a Java main class name".into());
    }
    let workspace = Workspace::new()?;
    let java = crate::jdk::select(&classpath, &class, 24)?.tool("java");
    let agent = workspace.agent(&java)?;
    let bootstrap = workspace.bootstrap(&java)?;
    let maps = workspace.0.join("jit.jsonl");
    let mut command = Command::new(&java);
    command
        .arg(format!(
            "-agentpath:{}={}\nL{};",
            agent.display(),
            maps.display(),
            class.replace('.', "/")
        ))
        .arg(format!("-javaagent:{}={class}", bootstrap.display()))
        // Compile selected methods on first invocation, without JDWP deoptimization.
        .args([
            "-Xcomp",
            "-Xbatch",
            "-XX:-TieredCompilation",
            "-XX:+UnlockDiagnosticVMOptions",
            "-XX:+DebugNonSafepoints",
        ])
        .arg(format!(
            "-XX:CompileCommand=compileonly,{}::*",
            class.replace('.', "/")
        ))
        .arg(format!(
            "-XX:CompileCommand=dontinline,{}::*",
            class.replace('.', "/")
        ))
        .arg("-cp")
        .arg(format!("{classpath}:{}", bootstrap.display()))
        .arg(&class)
        .args(&program_args)
        .env("LC_ALL", "C");
    let engine = engine::Engine::launch(&mut command, events, &maps)?;
    control::run(
        engine,
        work,
        events,
        &maps,
        &workspace.0,
        source_breakpoints,
        initial_method,
    )
}

#[cfg(test)]
mod tests;

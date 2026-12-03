use serde::Deserialize;
use std::{
    io::{BufRead, BufReader, Write},
    process::{Child, Stdio},
    sync::mpsc::{self, Receiver, Sender},
    thread,
};

pub struct Reply {
    pub command: String,
    pub text: String,
}
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct Frame {
    pub index: usize,
    pub description: String,
}
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct JavaThread {
    pub id: String,
    pub name: String,
}
#[derive(Default, Deserialize)]
#[serde(default)]
pub struct State {
    pub kind: String,
    pub thread: String,
    pub frame: usize,
    pub location: Option<crate::disasm::Location>,
    pub stack: Option<Vec<Frame>>,
    pub threads: Option<Vec<JavaThread>>,
    pub breakpoints: Vec<String>,
}
#[derive(Deserialize)]
struct Envelope {
    command: String,
    text: String,
    state: Option<serde_json::Value>,
    complete: bool,
}

pub struct Session {
    tx: Sender<(String, bool)>,
    pub rx: Receiver<Reply>,
    child: Option<Child>,
    inspector: Sender<crate::inspection::transport::Request>,
    inspector_agent: Option<crate::inspection::transport::Agent>,
}
impl Session {
    #[cfg(test)]
    pub fn start(
        classpath: &str,
        sourcepath: &str,
        target: &str,
        attach: bool,
    ) -> Result<Self, String> {
        Self::start_with_args(classpath, sourcepath, target, attach, &[])
    }
    pub fn start_with_args(
        classpath: &str,
        _sourcepath: &str,
        target: &str,
        attach: bool,
        program_args: &[String],
    ) -> Result<Self, String> {
        let jdk = crate::jdk::select(classpath, target, 17)?;
        let agent = crate::inspection::transport::Agent::build(&jdk)?;
        let mut child = jdk
            .command("java")
            .args(["--add-modules", "jdk.jdi", "-cp"])
            .arg(&agent.classes)
            .arg("JfDebugger")
            .arg(agent.socket())
            .arg(classpath)
            .arg(target)
            .arg(attach.to_string())
            .args(program_args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| format!("Cannot start JDI backend: {e}"))?;
        let mut stdin = child.stdin.take().unwrap();
        let stdout = child.stdout.take().unwrap();
        let stderr = child.stderr.take().unwrap();
        let (tx, work) = mpsc::channel::<(String, bool)>();
        let (events, rx) = mpsc::channel();
        let (ack, done) = mpsc::channel();
        let inspector = agent.connect(events.clone());
        let output = events.clone();
        thread::spawn(move || {
            for line in BufReader::new(stdout).lines() {
                let result = line.map_err(|e| e.to_string()).and_then(|line| {
                    serde_json::from_str::<Envelope>(&line)
                        .map_err(|e| format!("Invalid JDI event: {e}"))
                });
                match result {
                    Ok(envelope) => {
                        if let Some(state) = envelope.state {
                            let _ = output.send(Reply {
                                command: "@state".into(),
                                text: state.to_string(),
                            });
                        }
                        let _ = output.send(Reply {
                            command: envelope.command,
                            text: envelope.text,
                        });
                        if envelope.complete {
                            let _ = ack.send(());
                        }
                    }
                    Err(error) => {
                        let _ = output.send(Reply {
                            command: "stream".into(),
                            text: error,
                        });
                    }
                }
            }
            let _ = output.send(Reply {
                command: "exit".into(),
                text: "JDI backend closed".into(),
            });
        });
        thread::spawn(move || {
            for line in BufReader::new(stderr).lines().map_while(Result::ok) {
                let _ = events.send(Reply {
                    command: "stream".into(),
                    text: format!("{line}\n"),
                });
            }
        });
        thread::spawn(move || {
            let mut pending = std::collections::VecDeque::new();
            let mut background = std::collections::VecDeque::new();
            loop {
                if pending.is_empty() && background.is_empty() {
                    match work.recv() {
                        Ok(item) => {
                            if item.1 {
                                background.push_back(item);
                            } else {
                                pending.push_back(item);
                            }
                        }
                        Err(_) => return,
                    }
                }
                for (command, expendable) in work.try_iter() {
                    if expendable {
                        if !background.iter().any(|(c, _)| c == &command) {
                            background.push_back((command, true));
                        }
                    } else {
                        background.clear();
                        pending.push_back((command, false));
                    }
                }
                let Some((command, _)) = pending.pop_front().or_else(|| background.pop_front())
                else {
                    continue;
                };
                let bytes = command.as_bytes();
                if stdin
                    .write_all(&(bytes.len() as u32).to_be_bytes())
                    .and_then(|_| stdin.write_all(bytes))
                    .and_then(|_| stdin.flush())
                    .is_err()
                {
                    return;
                }
                if done.recv().is_err() {
                    return;
                }
            }
        });
        Ok(Self {
            tx,
            rx,
            child: Some(child),
            inspector,
            inspector_agent: Some(agent),
        })
    }
    pub fn send(&self, command: impl Into<String>) {
        let _ = self.tx.send((command.into(), false));
    }
    pub fn inspect(&self, command: impl Into<String>) {
        let _ = self.tx.send((command.into(), true));
    }
    pub fn inspect_values(&self, request: crate::inspection::transport::Request) {
        let _ = self.inspector.send(request);
    }
}
impl Drop for Session {
    fn drop(&mut self) {
        // EOF lets the helper terminate its launched VM or detach from an attached VM.
        let (replacement, _) = mpsc::channel();
        drop(std::mem::replace(&mut self.tx, replacement));
        let child = self.child.take();
        let agent = self.inspector_agent.take();
        if let Some(mut child) = child {
            let _ = thread::Builder::new()
                .name("jf-session-cleanup".into())
                .spawn(move || {
                    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
                    while std::time::Instant::now() < deadline {
                        if child.try_wait().ok().flatten().is_some() {
                            drop(agent);
                            return;
                        }
                        thread::sleep(std::time::Duration::from_millis(10));
                    }
                    let _ = child.kill();
                    let _ = child.wait();
                    drop(agent);
                });
        }
    }
}
pub fn disassemble(classpath: String, class: String, tx: Sender<Reply>) {
    thread::spawn(move || {
        let text = match crate::jdk::select(&classpath, &class, 0) {
            Ok(jdk) => match jdk
                .command("javap")
                .args(["-classpath", &classpath, "-c", "-l", "-p", &class])
                .output()
            {
                Ok(output) => {
                    let text = format!(
                        "{}{}",
                        String::from_utf8_lossy(&output.stdout),
                        String::from_utf8_lossy(&output.stderr)
                    );
                    if output.status.success() {
                        text
                    } else {
                        format!(
                            "Cannot disassemble with Java {} ({}):\n{text}",
                            jdk.version,
                            jdk.home.display()
                        )
                    }
                }
                Err(e) => format!("Cannot start {}: {e}", jdk.tool("javap").display()),
            },
            Err(e) => e,
        };
        let _ = tx.send(Reply {
            command: format!("javap:{class}\0{classpath}"),
            text,
        });
    });
}
#[cfg(test)]
mod integration {
    use super::*;
    use std::time::Duration;
    #[test]
    fn disassembly_uses_a_jdk_that_can_read_the_compiler_output() {
        let dir = std::env::temp_dir().join(format!("jf-jdk-disasm-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let source = dir.join("VersionProbe.java");
        std::fs::write(
            &source,
            "public class VersionProbe { public static int value() { return 42; } }",
        )
        .unwrap();
        let compiler = crate::jdk::select(".", "", 0).unwrap();
        assert!(
            compiler
                .command("javac")
                .arg("-g")
                .arg(source)
                .status()
                .unwrap()
                .success()
        );
        let (tx, rx) = std::sync::mpsc::channel();
        disassemble(
            dir.to_string_lossy().into_owned(),
            "VersionProbe".into(),
            tx,
        );
        let reply = rx.recv_timeout(Duration::from_secs(10)).unwrap();
        assert!(
            reply.text.contains("bipush"),
            "Disassembly failed: {}",
            reply.text
        );
        assert!(!reply.text.contains("Unsupported class file version"));
        std::fs::remove_dir_all(dir).unwrap();
    }
}

#[cfg(test)]
#[path = "backend_tests.rs"]
mod jdi_tests;

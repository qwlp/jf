use std::{
    io::{Read, Write},
    process::{Child, Stdio},
    sync::mpsc::{self, Receiver, Sender},
    thread,
};

pub struct Reply {
    pub command: String,
    pub text: String,
}
enum WorkerEvent {
    Data(Vec<u8>),
    Closed,
    Command(String, bool),
}
pub struct Session {
    tx: Sender<WorkerEvent>,
    pub rx: Receiver<Reply>,
    child: Child,
    inspector: Sender<crate::inspection::transport::Request>,
    _inspector_agent: crate::inspection::transport::Agent,
}
impl Session {
    pub fn start(
        classpath: &str,
        sourcepath: &str,
        target: &str,
        attach: bool,
    ) -> Result<Self, String> {
        let jdk = crate::jdk::select(classpath, target, 17)?;
        let agent = crate::inspection::transport::Agent::build(&jdk)?;
        let mut command = jdk.command("jdb");
        command.arg(agent.argument());
        command.args(["-classpath", classpath, "-sourcepath", sourcepath]);
        if attach {
            command.args(["-attach", target]);
        } else {
            command.arg(target);
        }
        command
            .env("LC_ALL", "C")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child = command
            .spawn()
            .map_err(|e| format!("Cannot start jdb: {e}"))?;
        let mut stdin = child.stdin.take().unwrap();
        let stdout = child.stdout.take().unwrap();
        let stderr = child.stderr.take().unwrap();
        let (tx, work) = mpsc::channel();
        let (events, rx) = mpsc::channel();
        let inspector = agent.connect(events.clone());
        for mut stream in [Box::new(stdout) as Box<dyn Read + Send>, Box::new(stderr)] {
            let tx = tx.clone();
            thread::spawn(move || {
                let mut buf = [0; 8192];
                loop {
                    match stream.read(&mut buf) {
                        Ok(0) | Err(_) => {
                            let _ = tx.send(WorkerEvent::Closed);
                            break;
                        }
                        Ok(n) => {
                            if tx.send(WorkerEvent::Data(buf[..n].to_vec())).is_err() {
                                break;
                            }
                        }
                    }
                }
            });
        }
        thread::spawn(move || {
            let mut pending = std::collections::VecDeque::<String>::new();
            let mut inspection = std::collections::VecDeque::<String>::new();
            let mut current = "startup".to_owned();
            let mut buffer = Vec::new();
            let mut line_start = 0;
            let mut emitted = 0;
            let mut ready = false;
            let mut closed = 0;
            while let Ok(event) = work.recv() {
                // Commands and output share a wakeup channel: there is no timed command poll.
                let batch = std::iter::once(event).chain(work.try_iter().take(63));
                for event in batch {
                    match event {
                        WorkerEvent::Command(cmd, background) => {
                            if cmd == "suspend" {
                                let _ = writeln!(stdin, "suspend");
                                let _ = stdin.flush();
                            } else if background {
                                if !inspection.contains(&cmd) {
                                    inspection.push_back(cmd);
                                }
                            } else {
                                inspection.clear();
                                pending.push_back(cmd);
                            }
                        }
                        WorkerEvent::Data(bytes) => {
                            for b in bytes {
                                buffer.push(b);
                                if b == b'\n' {
                                    if events
                                        .send(Reply {
                                            command: "stream".into(),
                                            text: String::from_utf8_lossy(&buffer[emitted..])
                                                .into_owned(),
                                        })
                                        .is_err()
                                    {
                                        return;
                                    }
                                    emitted = buffer.len();
                                    line_start = buffer.len();
                                }
                                // Only a space can finish a prompt; inspect the last line, not all output.
                                if b == b' '
                                    && is_prompt(&String::from_utf8_lossy(&buffer[line_start..]))
                                {
                                    let text = String::from_utf8_lossy(&buffer).into_owned();
                                    let paused = text.ends_with("] ");
                                    let _ = events.send(Reply {
                                        command: "stream".into(),
                                        text: String::from_utf8_lossy(&buffer[emitted..])
                                            .into_owned(),
                                    });
                                    let running =
                                        ["run", "cont", "next", "step", "step up", "stepi"]
                                            .contains(&current.as_str());
                                    ready = paused
                                        || !running
                                        || text.contains("exited")
                                        || text.contains("Nothing suspended")
                                        || (running
                                            && text.trim() != ">"
                                            && !text.starts_with("run "));
                                    if events
                                        .send(Reply {
                                            command: current.clone(),
                                            text,
                                        })
                                        .is_err()
                                    {
                                        return;
                                    }
                                    buffer.clear();
                                    line_start = 0;
                                    emitted = 0;
                                }
                            }
                        }
                        WorkerEvent::Closed => {
                            closed += 1;
                        }
                    }
                }
                if closed == 2 {
                    let _ = events.send(Reply {
                        command: "stream".into(),
                        text: String::from_utf8_lossy(&buffer[emitted..]).into_owned(),
                    });
                    let _ = events.send(Reply {
                        command: "exit".into(),
                        text: String::from_utf8_lossy(&buffer).into_owned(),
                    });
                    break;
                }
                if ready && let Some(cmd) = pending.pop_front().or_else(|| inspection.pop_front()) {
                    if writeln!(stdin, "{cmd}")
                        .and_then(|_| stdin.flush())
                        .is_err()
                    {
                        break;
                    }
                    current = cmd;
                    ready = false;
                }
            }
        });
        Ok(Self {
            tx,
            rx,
            child,
            inspector,
            _inspector_agent: agent,
        })
    }
    pub fn send(&self, command: impl Into<String>) {
        let _ = self.tx.send(WorkerEvent::Command(command.into(), false));
    }
    pub fn inspect_values(&self, request: crate::inspection::transport::Request) {
        let _ = self.inspector.send(request);
    }
    /// Inspection is expendable: new user commands discard queued stale queries.
    pub fn inspect(&self, command: impl Into<String>) {
        let _ = self.tx.send(WorkerEvent::Command(command.into(), true));
    }
}
impl Drop for Session {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
fn is_prompt(text: &str) -> bool {
    let line = text.rsplit('\n').next().unwrap_or(text);
    line == "> "
        || (line.ends_with("] ")
            && line.rsplit_once('[').is_some_and(|(name, tail)| {
                !name.is_empty()
                    && name.trim() == name
                    && !name.contains(['=', ':', '(', ')'])
                    && tail.trim_end_matches("] ").parse::<u32>().is_ok()
            }))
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
mod tests {
    use super::*;
    #[test]
    fn prompts() {
        assert!(is_prompt("Initializing jdb ...\n> "));
        assert!(is_prompt("Breakpoint hit\nmain[12] "));
        assert!(!is_prompt("array[1]"));
        assert!(!is_prompt("main[abc] "));
        assert!(!is_prompt("  [1] "));
        assert!(!is_prompt("args = instance of java.lang.String[0] "));
        assert!(!is_prompt("  field: int[3] "));
        assert!(is_prompt("Worker thread[2] "));
    }
}

#[cfg(test)]
mod integration {
    use super::*;
    use std::process::Command;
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
    #[test]
    fn real_jdb_breakpoint_locals_step_and_bytecode() {
        let dir = std::env::temp_dir().join(format!("jf-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let source = dir.join("Probe.java");
        std::fs::write(&source, "public class Probe {\n public static void main(String[] args) {\n int value = 7;\n show(value);\n }\n static void show(int argument) {\n System.out.println(argument);\n }\n}\n").unwrap();
        assert!(
            Command::new("javac")
                .arg("-g")
                .arg(&source)
                .status()
                .unwrap()
                .success()
        );
        let path = dir.to_str().unwrap();
        let session = Session::start(path, path, "Probe", false).unwrap();
        fn until(s: &Session, needle: &str) -> String {
            let deadline = std::time::Instant::now() + Duration::from_secs(15);
            let mut text = String::new();
            while std::time::Instant::now() < deadline {
                let r =
                    s.rx.recv_timeout(Duration::from_secs(5))
                        .expect("jdb response timed out");
                if r.command == "stream" {
                    continue;
                }
                text.push_str(&r.text);
                if text.contains(needle) {
                    return text;
                }
            }
            panic!("Missing {needle}: {text}");
        }
        until(&session, "> ");
        session.send("stop at Probe:4");
        until(&session, "breakpoint");
        session.send("run");
        until(&session, "main[1]");
        session.send("locals");
        assert!(until(&session, "main[1]").contains("value = 7"));
        session.send("where");
        assert!(until(&session, "main[1]").contains("Probe.main"));
        session.send("step");
        until(&session, "Step completed");
        session.send("where");
        assert!(until(&session, "main[1]").contains("[2]"));
        session.send("up 1");
        until(&session, "main[2]");
        session.send("locals");
        assert!(until(&session, "main[2]").contains("value = 7"));
        session.send("down 1");
        until(&session, "main[1]");
        session.send("locals");
        assert!(until(&session, "main[1]").contains("argument = 7"));

        // A step must overtake stale inspection, rather than waiting for the queue.
        for i in 0..200 {
            session.inspect(format!("print {i}"));
        }
        session.send("next");
        let mut stale = 0;
        loop {
            let r = session.rx.recv_timeout(Duration::from_secs(5)).unwrap();
            if r.command == "stream" {
                continue;
            }
            if r.command.starts_with("print ") {
                stale += 1;
            }
            if r.command == "next" && r.text.contains("Step completed") {
                break;
            }
        }
        assert!(stale < 200, "Step waited for all stale inspection queries");
        let (tx, rx) = mpsc::channel();
        disassemble(path.into(), "Probe".into(), tx);
        let code = rx.recv_timeout(Duration::from_secs(5)).unwrap();
        assert!(code.text.contains("bipush"));
        drop(session);
        std::fs::remove_dir_all(dir).unwrap();
    }
}

use super::*;
use std::{
    fs,
    path::PathBuf,
    time::{Duration, Instant},
};

struct Fixture(PathBuf);
impl Fixture {
    fn new(name: &str, source: &str) -> Self {
        let path = std::env::temp_dir().join(format!("jf JDI {name} {}", std::process::id()));
        fs::create_dir_all(&path).unwrap();
        let file = path.join(format!("{name}.java"));
        fs::write(&file, source).unwrap();
        assert!(
            crate::jdk::select(".", "", 17)
                .unwrap()
                .command("javac")
                .arg("-g")
                .arg(file)
                .status()
                .unwrap()
                .success()
        );
        Self(path)
    }
    fn start(&self, name: &str) -> Session {
        Session::start(
            self.0.to_str().unwrap(),
            self.0.to_str().unwrap(),
            name,
            false,
        )
        .unwrap()
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
fn state(session: &Session, kind: &str) -> State {
    let deadline = Instant::now() + Duration::from_secs(15);
    let mut transcript = String::new();
    loop {
        let reply = session
            .rx
            .recv_timeout(deadline.saturating_duration_since(Instant::now()))
            .unwrap_or_else(|e| panic!("Waiting for {kind}: {e}\n{transcript}"));
        transcript.push_str(&format!("{}: {}\n", reply.command, reply.text));
        if reply.command == "@state" {
            let event: State = serde_json::from_str(&reply.text).unwrap();
            if event.kind == kind {
                return event;
            }
            assert_ne!(event.kind, "error", "{transcript}");
        }
    }
}
fn command(session: &Session, command: &str) -> String {
    session.send(command);
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        let reply = session
            .rx
            .recv_timeout(deadline.saturating_duration_since(Instant::now()))
            .unwrap();
        if reply.command == command {
            return reply.text;
        }
    }
}

#[test]
fn jdi_breakpoints_frames_bytecode_priority_suspend_and_exit() {
    let fixture = Fixture::new(
        "Probe",
        "public class Probe {\n public static void main(String[] args) throws Exception {\n int value = 7;\n show(value);\n for (int i=0;i<100;i++) Thread.sleep(2);\n }\n static void show(int argument) {\n System.out.println(argument);\n }\n}\n",
    );
    let session = fixture.start("Probe");
    state(&session, "ready");
    assert!(command(&session, "stop at Probe:4").contains("Deferring"));
    session.send("run");
    let stopped = state(&session, "paused");
    assert_eq!(stopped.location.unwrap().line, 4);
    assert!(command(&session, "locals").contains("value = 7"));
    session.send("step");
    let stopped = state(&session, "paused");
    assert_eq!(stopped.location.unwrap().method, "show");
    assert_eq!(stopped.stack.unwrap().len(), 2);
    command(&session, "up 1");
    assert!(command(&session, "locals").contains("value = 7"));
    session.send("down 1");
    let selected = state(&session, "frame");
    assert_eq!(selected.frame, 1);
    assert!(command(&session, "locals").contains("argument = 7"));
    session.send("stepi");
    let stopped = state(&session, "paused");
    assert!(stopped.location.unwrap().bci.unwrap() > 0);
    for i in 0..200 {
        session.inspect(format!("print argument{}", " ".repeat(i)));
    }
    session.send("step up");
    let mut stale = 0;
    let deadline = Instant::now() + Duration::from_secs(15);
    let stopped = loop {
        let reply = session
            .rx
            .recv_timeout(deadline.saturating_duration_since(Instant::now()))
            .unwrap();
        if reply.command.starts_with("print ") {
            stale += 1;
        }
        if reply.command == "@state" {
            let event: State = serde_json::from_str(&reply.text).unwrap();
            assert_ne!(event.kind, "error", "{}", reply.text);
            if event.kind == "paused" {
                break event;
            }
        }
    };
    assert!(stale < 200, "Step waited for every stale inspection query");
    assert_eq!(stopped.location.unwrap().method, "main");
    command(&session, "clear Probe:4");
    assert!(!command(&session, "stop").contains("Probe:4"));
    session.send("cont");
    state(&session, "running");
    session.send("suspend");
    state(&session, "paused");
    session.send("threads");
    let threads = state(&session, "threads").threads.unwrap();
    assert!(threads.iter().any(|t| t.name.starts_with("main")));
    session.send("cont");
    state(&session, "exited");
}

#[test]
fn jdi_exception_requests_filter_exception_type_and_command_errors_recover() {
    let fixture = Fixture::new(
        "Throws",
        "public class Throws { public static void main(String[] args) { try { throw new IllegalStateException(\"probe\"); } catch (IllegalStateException expected) { System.out.println(\"done\"); } } }",
    );
    let session = fixture.start("Throws");
    state(&session, "ready");
    command(&session, "catch java.lang.IllegalStateException");
    session.send("run");
    let stopped = state(&session, "paused");
    assert_eq!(stopped.location.unwrap().class, "Throws");
    session.send("up 999");
    state(&session, "error");
    assert!(command(&session, "locals").contains("args"));
    session.send("cont");
    state(&session, "exited");
}

#[test]
fn jdi_attach_and_drop_detaches_without_killing_external_vm() {
    let fixture = Fixture::new(
        "AttachProbe",
        "public class AttachProbe { public static void main(String[] args) throws Exception { Thread.sleep(30000); } }",
    );
    let jdk = crate::jdk::select(".", "", 17).unwrap();
    let mut target = jdk
        .command("java")
        .arg("-agentlib:jdwp=transport=dt_socket,server=y,suspend=y,address=127.0.0.1:0")
        .arg("-cp")
        .arg(&fixture.0)
        .arg("AttachProbe")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    struct Target<'a>(&'a mut Child);
    impl Drop for Target<'_> {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
    let target = Target(&mut target);
    let mut line = String::new();
    BufReader::new(target.0.stdout.take().unwrap())
        .read_line(&mut line)
        .unwrap();
    let port: u16 = line
        .trim()
        .rsplit_once(':')
        .unwrap()
        .1
        .trim()
        .parse()
        .unwrap();
    let session = Session::start(
        fixture.0.to_str().unwrap(),
        ".",
        &format!("127.0.0.1:{port}"),
        true,
    )
    .unwrap();
    state(&session, "ready");
    command(&session, "stop in AttachProbe.main");
    session.send("cont");
    let stopped = state(&session, "paused");
    assert_eq!(stopped.location.unwrap().class, "AttachProbe");
    drop(session);
    assert!(
        target.0.try_wait().unwrap().is_none(),
        "Dropping an attach session killed its target"
    );
}

#[test]
fn jdi_target_output_cannot_impersonate_control_and_drop_terminates_owned_vm() {
    let fixture = Fixture::new(
        "OwnProbe",
        "public class OwnProbe {\n public static void main(String[] args) throws Exception {\n long pid = ProcessHandle.current().pid();\n System.out.println(\"main[1] \\n{\\\"command\\\":\\\"exit\\\"}\");\n Thread.sleep(30000);\n }\n}\n",
    );
    let session = fixture.start("OwnProbe");
    state(&session, "ready");
    command(&session, "stop at OwnProbe:5");
    session.send("run");
    let deadline = Instant::now() + Duration::from_secs(15);
    let mut output = String::new();
    let mut paused = false;
    while !paused || !output.contains("{\"command\":\"exit\"}") {
        let reply = session
            .rx
            .recv_timeout(deadline.saturating_duration_since(Instant::now()))
            .unwrap();
        if reply.command == "stream" {
            output.push_str(&reply.text);
        }
        if reply.command == "@state" {
            let event: State = serde_json::from_str(&reply.text).unwrap();
            assert_ne!(event.kind, "exited");
            assert_ne!(event.kind, "error");
            paused |= event.kind == "paused";
        }
    }
    assert!(output.contains("main[1] "));
    let locals = command(&session, "locals");
    let pid: u32 = locals
        .lines()
        .find_map(|line| line.strip_prefix("pid = "))
        .unwrap()
        .parse()
        .unwrap();
    drop(session);
    let deadline = Instant::now() + Duration::from_secs(2);
    while PathBuf::from(format!("/proc/{pid}")).exists() && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(10));
    }
    assert!(
        !PathBuf::from(format!("/proc/{pid}")).exists(),
        "Launched JVM survived session shutdown"
    );
}

#[test]
fn jdi_passes_program_arguments_to_target() {
    let fixture = Fixture::new(
        "ArgsProbe",
        "public class ArgsProbe {\n public static void main(String[] args) {\n System.out.println(\"ARGS=\" + String.join(\"|\", args));\n }\n}\n",
    );
    let cp = fixture.0.to_string_lossy().into_owned();
    let args = vec!["hello".to_string(), "two words".to_string(), "--flag".to_string()];
    let session = Session::start_with_args(&cp, &cp, "ArgsProbe", false, &args).unwrap();
    state(&session, "ready");
    session.send("run");
    let deadline = Instant::now() + Duration::from_secs(15);
    let mut output = String::new();
    let mut exited = false;
    while !exited {
        let reply = session
            .rx
            .recv_timeout(deadline.saturating_duration_since(Instant::now()))
            .unwrap();
        if reply.command == "stream" {
            output.push_str(&reply.text);
        }
        if reply.command == "@state" {
            let event: State = serde_json::from_str(&reply.text).unwrap();
            if event.kind == "exited" {
                exited = true;
            }
        }
    }
    assert!(
        output.contains("ARGS=hello|two words|--flag"),
        "Program arguments were not delivered to target: {output}"
    );
}

#[test]
fn jdi_step_out_of_loop_and_run_to_line() {
    let fixture = Fixture::new(
        "LoopProbe",
        "public class LoopProbe {\n\
         \tpublic static void main(String[] args) {\n\
         \t\tint sum = 0;\n\
         \t\tfor (int i = 0; i < 1000; i++) {\n\
         \t\t\tsum += i;\n\
         \t\t}\n\
         \t\tint afterFirst = sum;\n\
         \t\tint nested = 0;\n\
         \t\tfor (int r = 0; r < 5; r++) {\n\
         \t\t\tfor (int c = 0; c < 10; c++) {\n\
         \t\t\t\tnested += 1;\n\
         \t\t\t}\n\
         \t\t\tnested += 100;\n\
         \t\t}\n\
         \t\tint done = afterFirst + nested;\n\
         \t\tSystem.out.println(done);\n\
         \t}\n\
         }\n",
    );
    let session = fixture.start("LoopProbe");
    state(&session, "ready");
    command(&session, "stop at LoopProbe:5");
    session.send("run");
    let hit = state(&session, "paused");
    assert_eq!(hit.location.unwrap().line, 5);
    // Clear permanent breakpoint so step out-loop doesn't re-hit line 5 on iteration 2.
    command(&session, "clear LoopProbe:5");

    // Step out of the 1000-iteration loop in one shot -> lands on line 7.
    session.send("step out-loop");
    let after_loop = state(&session, "paused");
    assert_eq!(after_loop.location.unwrap().line, 7);
    let locals = command(&session, "locals");
    assert!(locals.contains("sum = 499500"), "Unexpected locals: {locals}");

    // Run to line 11 (inside inner nested loop).
    session.send("until LoopProbe:11");
    let in_nested = state(&session, "paused");
    assert_eq!(in_nested.location.unwrap().line, 11);
    assert!(
        in_nested.breakpoints.is_empty(),
        "Temporary until breakpoint leaked into permanent breakpoints"
    );

    // Step out of inner loop -> lands on line 13 (still inside outer loop).
    session.send("step out-loop");
    let after_inner = state(&session, "paused");
    assert_eq!(after_inner.location.unwrap().line, 13);

    // Step out of outer loop -> lands on line 15 (after both loops).
    session.send("step out-loop");
    let after_outer = state(&session, "paused");
    assert_eq!(after_outer.location.unwrap().line, 15);
    let locals = command(&session, "locals");
    assert!(locals.contains("nested = 550"), "Unexpected locals: {locals}");
}

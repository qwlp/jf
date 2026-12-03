use super::*;

fn stopped(session: &Session) -> Snapshot {
    let deadline = Instant::now() + Duration::from_secs(30);
    let mut log = String::new();
    loop {
        match session
            .rx
            .recv_timeout(deadline.saturating_duration_since(Instant::now()))
        {
            Ok(Event::Stopped(s)) => return s,
            Ok(Event::Log(s)) => log.push_str(&s),
            Ok(Event::Failed(e)) => panic!("Native debugger failed: {e}\n{log}"),
            Ok(Event::Exited) => panic!("Native target exited before stopping\n{log}"),
            Ok(_) => {}
            Err(e) => panic!("Native stop timed out: {e}\n{log}"),
        }
    }
}

#[test]
fn live_jit_native_instruction_stepping() {
    let workspace = Workspace::new().unwrap();
    let source = workspace.0.join("JitProbe.java");
    fs::write(&source, "public class JitProbe {\n static volatile int sink;\n public static void main(String[] args) {\n  int sum = 0;\n  for (int i = 0; i < 1000; i++) {\n   switch (i & 3) { case 0: sum += i; break; case 1: sum -= i; break; default: sum += i * 7; }\n   sink = sum;\n  }\n  System.out.println(sum);\n }\n}\n").unwrap();
    let javac = java_binary().unwrap().with_file_name("javac");
    let result = Command::new(javac).arg("-g").arg(&source).output().unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let session = Session::start(
        workspace.0.to_string_lossy().into_owned(),
        "JitProbe".into(),
    );
    let mut snapshot = stopped(&session);
    let method = snapshot
        .method
        .as_ref()
        .expect("First stop must be in compiled Java code");
    assert_eq!(method.method, "main");
    assert!(method.size > 0);
    assert!(
        !method.mappings.is_empty(),
        "No source mappings: {snapshot:?}"
    );
    let mut mapped = false;
    let mut latencies = Vec::new();
    for _ in 0..30 {
        let i = snapshot
            .instructions
            .iter()
            .position(|i| i.address == snapshot.pc)
            .unwrap();
        let instruction = &snapshot.instructions[i];
        assert!(!instruction.bytes.is_empty());
        let expected = snapshot.instructions.get(i + 1).map(|i| i.address);
        let simple = !["call", "ret", "j", "b", "syscall"]
            .iter()
            .any(|s| instruction.text.starts_with(s));
        let old_pc = snapshot.pc;
        let step_start = Instant::now();
        session.send(Action::Next);
        snapshot = stopped(&session);
        latencies.push(step_start.elapsed().as_micros());
        assert_ne!(snapshot.pc, old_pc, "Instruction pointer did not advance");
        if simple && let Some(expected) = expected {
            assert_eq!(
                snapshot.pc, expected,
                "Did not execute exactly one instruction"
            );
        }
        assert!(
            snapshot
                .instructions
                .iter()
                .any(|i| i.address == snapshot.pc)
        );
        assert!(snapshot.registers.iter().any(
            |(name, value)| ["rip", "pc"].contains(&name.as_str())
                && u64::from_str_radix(value.trim_start_matches("0x"), 16).ok()
                    == Some(snapshot.pc)
        ));
        mapped |= snapshot
            .method
            .as_ref()
            .and_then(|m| m.location(snapshot.pc))
            .is_some_and(|l| l.line > 0 && l.bci >= 0);
    }
    latencies.sort_unstable();
    eprintln!(
        "In-process native step latency: median={}us max={}us",
        latencies[latencies.len() / 2],
        latencies.last().unwrap()
    );
    assert!(mapped, "Never reached a mapped Java line");
    let javap = Command::new(java_binary().unwrap().with_file_name("javap"))
        .args(["-c", "-l", "-p", "-classpath"])
        .arg(&workspace.0)
        .arg("JitProbe")
        .output()
        .unwrap();
    let listing = crate::Listing::parse("JitProbe", &String::from_utf8_lossy(&javap.stdout));
    for mapping in &snapshot.method.as_ref().unwrap().mappings {
        if mapping.bci >= 0 && mapping.method == "main" && mapping.line > 0 {
            let location = crate::Location {
                class: "JitProbe".into(),
                method: "main".into(),
                line: mapping.line,
                bci: Some(mapping.bci as u32),
            };
            let row = listing
                .active_row(&location)
                .expect("Native BCI must map to original bytecode");
            assert_eq!(listing.rows[row].offset, Some(mapping.bci as u32));
        }
    }

    session.send(Action::Step);
    let step = stopped(&session);
    assert!(step.instructions.iter().any(|i| i.address == step.pc));
    session.send(Action::Continue);
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        match session
            .rx
            .recv_timeout(deadline.saturating_duration_since(Instant::now()))
            .unwrap()
        {
            Event::Exited => break,
            Event::Stopped(_) => session.send(Action::Continue),
            Event::Failed(e) => panic!("{e}"),
            _ => {}
        }
    }
}

#[test]
fn maps_versions_unloads_and_missing_source() {
    let mut method = CompiledMethod {
        address: 100,
        size: 20,
        class: "LProbe;".into(),
        method: "test".into(),
        signature: "()V".into(),
        code: String::new(),
        mappings: vec![Mapping {
            address: 105,
            line: 3,
            bci: 0,
            class: "LProbe;".into(),
            method: "test".into(),
            signature: "()V".into(),
        }],
    };
    assert!(method.location(100).is_none());
    assert_eq!(method.location(110).unwrap().line, 3);
    assert!(method.location(120).is_none());
    method.mappings[0].line = 0;
    assert_eq!(method.location(110).unwrap().line, 0);
    let dir = Workspace::new().unwrap();
    let file = dir.0.join("maps");
    fs::write(&file, "{\"event\":\"load\",\"address\":100,\"size\":20,\"class\":\"LProbe;\",\"method\":\"test\",\"signature\":\"()V\",\"mappings\":[]}\n{\"event\":\"unload\",\"address\":100}\n{\"partial\"").unwrap();
    assert!(Catalog::read(&file).unwrap().live_methods().is_empty());
}

fn snapshot_fixture(start: u64, row: usize, rax: &str) -> Snapshot {
    let pc = start + row as u64 * 4;
    Snapshot {
        pc,
        thread: "1".into(),
        reason: "end-stepping-range".into(),
        method: None,
        instructions: (0..80)
            .map(|i| Instruction {
                address: start + i * 4,
                bytes: "48 89 c0".into(),
                text: "mov rax,rax".into(),
                location: None,
            })
            .collect(),
        registers: vec![
            ("rax".into(), rax.into()),
            ("rbx".into(), "0x10".into()),
            ("rip".into(), format!("{pc:#x}")),
        ],
    }
}

#[test]
fn runtime_listing_keeps_its_address_origin() {
    let window = CodeWindow {
        start: 0x1000,
        end: 0x1100,
        instructions: vec![0x1000, 0x1004, 0x1007],
        ..Default::default()
    };
    assert_eq!(window.range(0x1004, None), (0x1000, 0x1100));
    assert_eq!(window.range(0x1007, None), (0x1000, 0x1100));
    // Never reuse an instruction stream when a branch enters a different boundary.
    assert_eq!(window.range(0x1005, None), (0x1005, 0x1105));
    assert_eq!(window.range(0x2000, None), (0x2000, 0x2100));
}

#[test]
fn stop_changes_survive_refresh_and_manual_browsing_stays_pinned() {
    let mut view = View::default();
    view.record_stop(snapshot_fixture(0x1000, 2, "0x1"), 25.);
    view.record_stop(snapshot_fixture(0x1000, 3, "0x2"), 25.);
    assert_eq!(view.last_instruction.as_ref().unwrap().address, 0x1008);
    assert_eq!(view.changes.get("rax").map(String::as_str), Some("0x1"));
    assert!(!view.changes.contains_key("rip"));
    view.record_stop(snapshot_fixture(0x1000, 3, "0x2"), 25.);
    assert!(
        view.changes.contains_key("rax"),
        "Refresh must preserve the last step's changes"
    );
    view.follow = false;
    view.record_stop(snapshot_fixture(0x2000, 1, "0x3"), 25.);
    assert_eq!(
        view.code[0].address, 0x1000,
        "Manual browsing was displaced"
    );
    assert_eq!(
        view.snapshot.as_ref().unwrap().pc,
        0x2004,
        "Live PC must still update"
    );
    view.follow = true;
    view.sync_code(25., true);
    assert_eq!(view.code[0].address, 0x2000);
    let mut other_thread = snapshot_fixture(0x2000, 2, "0x4");
    other_thread.thread = "2".into();
    view.record_stop(other_thread, 25.);
    assert!(
        view.changes.is_empty(),
        "Registers from different threads must not be compared"
    );
}

#[gpui::test]
fn visible_native_steps_preserve_screen_position(cx: &mut gpui::TestAppContext) {
    use crate::*;
    cx.update(|cx| cx.set_global(Theme::load(None)));
    let (view, cx) = cx.add_window_view(|_, cx| {
        let mut debugger = Debugger::new(cx);
        debugger.layout_path = None;
        debugger.layout = dock::Layout::default();
        debugger.layout.activate(dock::Tab::NativeAssembly);
        debugger.native.show_registers = false;
        debugger.native.paused = true;
        debugger
            .native
            .record_stop(snapshot_fixture(0x1000, 10, "0x1"), 25.);
        debugger
    });
    cx.run_until_parked();
    let row = view.update(cx, |s, cx| {
        let handle = s.native.scroll.0.borrow().base_handle.clone();
        let height = f32::from(handle.bounds().size.height);
        assert!(
            height > 100.,
            "Native list did not get a usable viewport: {height}"
        );
        let row = ((200. + height / 2.) / 25.) as usize;
        handle.set_offset(point(px(0.), px(-200.)));
        s.native
            .record_stop(snapshot_fixture(0x1000, row, "0x1"), 25.);
        cx.notify();
        row
    });
    cx.run_until_parked();
    let selector: &'static str =
        Box::leak(format!("native-{:x}", 0x1000 + (row + 1) * 4).into_boxed_str());
    let before = cx.debug_bounds(selector).unwrap();
    view.update(cx, |s, cx| {
        s.native
            .record_stop(snapshot_fixture(0x1000, row + 1, "0x2"), 25.);
        cx.notify();
    });
    cx.run_until_parked();
    let after = cx.debug_bounds(selector).unwrap();
    assert_eq!(
        before.origin.y, after.origin.y,
        "Every step must not recenter the listing"
    );
    cx.simulate_event(ScrollWheelEvent {
        position: after.center(),
        delta: ScrollDelta::Lines(point(0., -2.)),
        ..Default::default()
    });
    cx.run_until_parked();
    view.update(cx, |s, cx| {
        assert!(
            !s.native.follow,
            "Manual wheel scrolling must pause following"
        );
        s.native
            .record_stop(snapshot_fixture(0x2000, 5, "0x3"), 25.);
        assert_eq!(s.native.code[0].address, 0x1000);
        s.act("native-follow", cx);
        assert!(s.native.follow);
        assert_eq!(s.native.code[0].address, 0x2000);
    });
}

fn stopped_with_catalog(session: &Session, catalog: &mut Catalog) -> Snapshot {
    let deadline = Instant::now() + Duration::from_secs(20);
    let mut log = String::new();
    loop {
        match session
            .rx
            .recv_timeout(deadline.saturating_duration_since(Instant::now()))
        {
            Ok(Event::Catalog(value)) => *catalog = value,
            Ok(Event::Stopped(snapshot)) => return snapshot,
            Ok(Event::Log(value) | Event::Notice(value)) => log.push_str(&value),
            Ok(Event::Failed(error)) => panic!("{error}\n{log}"),
            Ok(Event::Exited) => panic!("Unexpected target exit\n{log}"),
            Ok(_) => {}
            Err(error) => panic!("Stop timed out: {error}\n{log}"),
        }
    }
}
fn bindings_until(session: &Session, predicate: impl Fn(&[control::Breakpoint]) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        match session
            .rx
            .recv_timeout(deadline.saturating_duration_since(Instant::now()))
            .unwrap()
        {
            Event::Breakpoints(bindings) if predicate(&bindings) => return,
            Event::Failed(error) => panic!("{error}"),
            _ => {}
        }
    }
}

#[test]
fn direct_backend_breakpoints_navigation_and_method_selection() {
    let workspace = Workspace::new().unwrap();
    let source = workspace.0.join("FeatureProbe.java");
    // Leave a bounded pause window so Continue/Pause cannot race normal target exit.
    fs::write(&source, "public class FeatureProbe {\n static volatile int sink;\n public static void main(String[] args) throws Exception {\n  int sum = 0;\n  for (int i = 0; i < 20; i++) {\n   sum += helper(i);\n   sink = sum;\n  }\n  System.out.println(sum);\n  Thread.sleep(250);\n }\n static int helper(int value) {\n  sink = value;\n  return value * 7 + 3;\n }\n}\n").unwrap();
    assert!(
        Command::new(java_binary().unwrap().with_file_name("javac"))
            .arg("-g")
            .arg(source)
            .status()
            .unwrap()
            .success()
    );
    let session = Session::start_options(
        workspace.0.to_string_lossy().into_owned(),
        "FeatureProbe".into(),
        vec![],
        "helper".into(),
        vec![],
    );
    let mut catalog = Catalog::default();
    let mut snapshot = stopped_with_catalog(&session, &mut catalog);
    assert_eq!(
        snapshot.method.as_ref().unwrap().method,
        "helper",
        "Startup method selection was ignored"
    );
    assert!(catalog.versions.iter().any(|v| v.method.method == "main"));
    let helper = catalog.at(snapshot.pc).unwrap().clone();
    assert!(helper.live && helper.latest);
    let line = helper.method.location(snapshot.pc).unwrap().line;
    session.send(Action::SourceBreakpoints(vec![format!(
        "FeatureProbe:{line}"
    )]));
    bindings_until(&session, |bindings| {
        bindings.iter().any(|b| b.source.is_some() && b.bound)
    });
    session.send(Action::SourceBreakpoints(vec!["FeatureProbe:99999".into()]));
    bindings_until(&session, |bindings| {
        bindings
            .iter()
            .any(|b| b.key == "FeatureProbe:99999" && !b.bound)
    });
    session.send(Action::SourceBreakpoints(vec![]));
    bindings_until(&session, |bindings| {
        bindings.iter().all(|b| b.source.is_none())
    });

    let row = snapshot
        .instructions
        .iter()
        .position(|i| i.address == snapshot.pc)
        .unwrap();
    let target = snapshot.instructions[row + 1].address;
    session.send(Action::ToggleBreakpoint(target));
    bindings_until(&session, |bindings| {
        bindings
            .iter()
            .any(|b| b.source.is_none() && b.bound && b.addresses == [target])
    });
    session.send(Action::RunTo(target));
    snapshot = stopped_with_catalog(&session, &mut catalog);
    assert_eq!(
        snapshot.pc, target,
        "Run-to stopped at the wrong instruction"
    );
    session.send(Action::Step);
    snapshot = stopped_with_catalog(&session, &mut catalog);
    assert_ne!(
        snapshot.pc, target,
        "Continuing an INT3 did not execute the original instruction"
    );
    session.send(Action::Continue);
    snapshot = stopped_with_catalog(&session, &mut catalog);
    assert_eq!(
        snapshot.pc, target,
        "Instruction breakpoint failed to re-arm on the next call"
    );
    session.send(Action::ToggleBreakpoint(target));
    bindings_until(&session, |bindings| {
        bindings
            .iter()
            .all(|b| b.source.is_some() || !b.addresses.contains(&target))
    });

    let old = snapshot
        .method
        .as_ref()
        .and_then(|m| m.location(snapshot.pc))
        .unwrap()
        .clone();
    session.send(Action::NextLine);
    snapshot = stopped_with_catalog(&session, &mut catalog);
    let new = snapshot
        .method
        .as_ref()
        .and_then(|m| m.location(snapshot.pc))
        .unwrap();
    assert_ne!(
        (&old.class, &old.method, old.line),
        (&new.class, &new.method, new.line)
    );
    session.send(Action::ThreadLock(true));
    session.send(Action::Step);
    snapshot = stopped_with_catalog(&session, &mut catalog);
    session.send(Action::ThreadLock(false));
    for _ in 0..100 {
        if snapshot.method.is_none() {
            break;
        }
        session.send(Action::Step);
        snapshot = stopped_with_catalog(&session, &mut catalog);
    }
    assert!(
        snapshot.method.is_none(),
        "Fixture never entered native/JVM runtime code"
    );
    session.send(Action::ReturnToJava);
    snapshot = stopped_with_catalog(&session, &mut catalog);
    assert!(
        snapshot.method.is_some(),
        "Return-to-Java did not reach mapped compiled code"
    );

    session.send(Action::RunToMethod("helper(I)I".into()));
    snapshot = stopped_with_catalog(&session, &mut catalog);
    assert_eq!(snapshot.method.as_ref().unwrap().method, "helper");
    session.send(Action::Inspect(helper.id));
    loop {
        match session.rx.recv_timeout(Duration::from_secs(10)).unwrap() {
            Event::Listing {
                version,
                instructions,
            } => {
                assert_eq!(version.id, helper.id);
                assert!(!instructions.is_empty());
                break;
            }
            Event::Failed(error) => panic!("{error}"),
            _ => {}
        }
    }
    session.send(Action::Continue);
    session.send(Action::Pause);
    snapshot = stopped_with_catalog(&session, &mut catalog);
    assert_eq!(
        snapshot.reason, "paused",
        "Pause must interrupt the selected JVM thread"
    );
    session.send(Action::Continue);
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        match session
            .rx
            .recv_timeout(deadline.saturating_duration_since(Instant::now()))
            .unwrap()
        {
            Event::Exited => break,
            Event::Stopped(_) => session.send(Action::Continue),
            Event::Failed(error) => panic!("{error}"),
            _ => {}
        }
    }
}

#[test]
fn compilation_history_survives_unload_and_address_reuse() {
    let workspace = Workspace::new().unwrap();
    let path = workspace.0.join("versions.jsonl");
    let load = |id, address, code| {
        serde_json::json!({"event":"load", "id":id, "address":address, "size":2, "class":"LProbe;", "method":"test", "signature":"()V", "code":code,
        "mappings":[{"address":address,"class":"LProbe;","method":"test","signature":"()V","bci":0,"line":7}]}).to_string()
    };
    fs::write(
        &path,
        format!(
            "{}\n{}\n{{\"event\":\"unload\",\"address\":4096}}\n{}\n",
            load(1, 4096, "90c3"),
            load(2, 8192, "90c3"),
            load(3, 4096, "c390")
        ),
    )
    .unwrap();
    use std::io::Write;
    let mut append = fs::OpenOptions::new().append(true).open(&path).unwrap();
    writeln!(append, "{{\"event\":\"unload\",\"address\":4096,\"id\":1}}").unwrap();
    let catalog = Catalog::read(&path).unwrap();
    assert_eq!(catalog.versions.len(), 3);
    assert_eq!(catalog.versions[2].revision, 3);
    assert!(!catalog.versions[0].live);
    assert!(catalog.versions[1].live && !catalog.versions[1].latest);
    assert!(catalog.versions[2].live && catalog.versions[2].latest);
    assert_eq!(catalog.at(4096).unwrap().id, 3);
    let saved = catalog::saved_instructions(&catalog.versions[0].method, &workspace.0).unwrap();
    assert_eq!(
        saved[0].text, "nop",
        "Old compilation must be decoded from saved bytes"
    );
    assert_eq!(saved[1].text, "ret");
    assert_eq!(catalog.mapped_addresses(|m| m.line == 7), vec![4096, 8192]);
}

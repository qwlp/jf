//! Display-backed interaction check, enabled explicitly with --smoke-test.
use super::*;
pub fn run_examples(window: WindowHandle<Debugger>, cx: &mut App) {
    let _ = std::fs::remove_file("/tmp/jf-example-ui-smoke.txt");
    cx.spawn(async move |cx| {
        window.update(cx, |s, _, cx| {
            // Loading a generated source link must select the real example too.
            s.fields[6] = cx.new(|cx| TextInput::new("examples/.build/sources/GsonWorkload.java", cx));
            s.act("open", cx);
            assert_eq!(s.value(2, cx), "GsonWorkload");
            assert!(s.value(0, cx).contains("gson-2.11.0.jar"));
            assert_eq!(s.value(7, cx), "roundTrip");
            s.toggle_breakpoint(18);
            s.act("launch", cx); cx.notify();
        }).unwrap();
        let mut paused = false;
        for _ in 0..300 {
            cx.background_executor().timer(Duration::from_millis(25)).await;
            paused = window.update(cx, |s, _, _| s.current_line == Some(18)
                && s.current_location.as_ref().is_some_and(|l| l.class == "GsonWorkload")).unwrap();
            if paused { break; }
        }
        window.update(cx, |s, _, cx| {
            assert!(paused, "Opened example ran the wrong target: {}\n{}", s.status, s.log);
            // Opening a library source while paused must preserve the active launch target.
            s.fields[6] = cx.new(|cx| TextInput::new("examples/large/gson/src/com/google/gson/JsonParser.java", cx));
            s.act("open", cx);
            assert_eq!(s.source_class, "com.google.gson.JsonParser");
            assert_eq!(s.value(2, cx), "GsonWorkload");
            assert!(s.session.is_some());
            assert!(s.breakpoints.contains("GsonWorkload:18"));
            s.act("cont", cx); cx.notify();
        }).unwrap();
        let mut finished = false;
        for _ in 0..300 {
            cx.background_executor().timer(Duration::from_millis(25)).await;
            finished = window.update(cx, |s, _, _| s.session.is_none() && s.status == "Application finished").unwrap();
            if finished { break; }
        }
        window.update(cx, |s, window, cx| {
            assert!(finished, "Finished Java session did not close: {}\n{}", s.status, s.log);
            window.dispatch_action(Box::new(Continue), cx);
        }).unwrap();
        let mut restarted = false;
        for _ in 0..300 {
            cx.background_executor().timer(Duration::from_millis(25)).await;
            restarted = window.update(cx, |s, _, _| s.session.is_some() && s.current_line == Some(18)
                && s.current_location.as_ref().is_some_and(|l| l.class == "GsonWorkload")).unwrap();
            if restarted { break; }
        }
        window.update(cx, |s, _, cx| {
            assert!(restarted, "F5 failed to restart selected example: {}\n{}", s.status, s.log);
            s.act("end", cx); cx.quit();
        }).unwrap();
        std::fs::write("/tmp/jf-example-ui-smoke.txt", "PASS: opening Gson selects matching launch settings, hits its source breakpoint, preserves active target while browsing library source, closes finished Java session, F5 restarts the selected target\n").unwrap();
    }).detach();
}
pub fn run(window: WindowHandle<Debugger>, cx: &mut App) {
    cx.spawn(async move |cx| {
        cx.background_executor().timer(Duration::from_millis(500)).await;
        window.update(cx,|s,_,cx|{s.inspector_tab="Locals".into();s.layout.activate(dock::Tab::Locals);cx.notify();}).unwrap();
        // Exercise the same state transitions used by the source gutter.
        for expected in [true,false,true] {
            window.update(cx,|s,_,cx|{s.toggle_breakpoint(5);cx.notify();}).unwrap();
            cx.background_executor().timer(Duration::from_millis(100)).await;
            window.update(cx,|s,_,_|assert_eq!(s.breakpoints.contains("Demo:5"),expected,"Gutter toggle failed")).unwrap();
        }
        // Run must honor a source breakpoint even when native mode is the default.
        window.update(cx, |s, window, cx| { s.toggle_breakpoint(3); window.dispatch_action(Box::new(Continue), cx); }).unwrap();
        let mut first_breakpoint = false;
        for _ in 0..150 {
            cx.background_executor().timer(Duration::from_millis(100)).await;
            first_breakpoint = window.update(cx, |s, _, _| s.current_line == Some(3) && s.session.is_some() && s.native.session.is_none()).unwrap();
            if first_breakpoint { break; }
        }
        window.update(cx, |s, _, cx| {
            assert!(first_breakpoint, "Run ignored the source breakpoint on line 3: {}\n{}", s.status, s.log);
            s.toggle_breakpoint(3); s.act("cont", cx);
        }).unwrap();
        let mut paused=false;
        for _ in 0..150 {
            cx.background_executor().timer(Duration::from_millis(100)).await;
            paused=window.update(cx,|s,_,_|s.current_line==Some(5)&&s.text("locals").contains("counter = 0")).unwrap();
            if paused {break;}
        }
        window.update(cx,|s,_,_|assert!(paused,"Failed to launch and inspect breakpoint: line={:?} locals={} log={}",s.current_line,s.text("locals"),s.log)).unwrap();
        // BCI, not a guessed source-line index, drives the disassembly cursor.
        window.update(cx,|s,_,_|{let row=s.bytecode_row.expect("Missing bytecode cursor");assert_eq!(s.listing.rows[row].offset,Some(9));}).unwrap();
        let generation=window.update(cx,|s,_,cx|{let g=s.pause_generation;s.act("stepi",cx);g}).unwrap();
        let mut instruction_stepped=false;
        for _ in 0..100 {cx.background_executor().timer(Duration::from_millis(10)).await;instruction_stepped=window.update(cx,|s,_,_|s.pause_generation>generation && s.bytecode_row.is_some_and(|r|s.listing.rows[r].offset==Some(10))).unwrap();if instruction_stepped{break;}}
        assert!(instruction_stepped,"Instruction stepping did not follow the real BCI");
        window.update(cx,|s,_,_|assert_eq!(s.current_line,Some(5))).unwrap();
        window.update(cx,|s,_,cx|s.act("next",cx)).unwrap();
        let mut stepped=false;
        for _ in 0..100 {
            cx.background_executor().timer(Duration::from_millis(100)).await;
            stepped=window.update(cx,|s,_,_|s.current_line==Some(6)).unwrap();
            if stepped {break;}
        }
        assert!(stepped,"Step over failed");
        window.update(cx,|s,_,_|assert_eq!(s.listing.rows[s.bytecode_row.unwrap()].offset,Some(16))).unwrap();
        window.update(cx,|s,_,_|assert_eq!(s.execution_motion.as_ref().unwrap().target,6.)).unwrap();
        let mut latency=Vec::new();
        for _ in 0..6 {
            let generation=window.update(cx,|s,_,cx|{let n=s.pause_generation;s.act("next",cx);n}).unwrap();
            let start=std::time::Instant::now();let mut done=false;
            for _ in 0..500 {
                cx.background_executor().timer(Duration::from_millis(4)).await;
                done=window.update(cx,|s,_,_|s.pause_generation>generation && s.step_started.is_none()).unwrap();
                if done {break;}
            }
            assert!(done,"Repeated stepping stalled");
            window.update(cx,|s,_,_|{let row=s.bytecode_row.expect("Bytecode cursor lost during a loop");assert_eq!(s.listing.rows[row].offset,s.current_location.as_ref().unwrap().bci);}).unwrap();
            latency.push(start.elapsed().as_micros());
        }
        latency.sort();eprintln!("App step latency: median={}us max={}us",latency[3],latency[5]);
        cx.background_executor().timer(Duration::from_millis(40)).await;
        window.update(cx,|s,_,_|assert!(s.value_changes.contains_key("counter"),"Changed locals did not receive feedback")).unwrap();
        cx.background_executor().timer(Duration::from_millis(750)).await;
        window.update(cx,|s,_,_|{assert!(s.value_changes.is_empty());assert!((s.execution_motion.as_ref().unwrap().value-s.current_line.unwrap() as f32).abs()<0.01);}).unwrap();

        // Step into a helper, select its caller, then return: every view follows method + BCI.
        for action in ["next","next","step"] {
            let generation=window.update(cx,|s,_,cx|{let g=s.pause_generation;s.act(action,cx);g}).unwrap();let mut stopped=false;
            for _ in 0..200 {cx.background_executor().timer(Duration::from_millis(5)).await;stopped=window.update(cx,|s,_,_|s.pause_generation>generation).unwrap();if stopped{break;}}
            assert!(stopped,"Method stepping stalled");
        }
        window.update(cx,|s,_,_|{assert_eq!(s.current_location.as_ref().unwrap().method,"square");assert_eq!(s.listing.rows[s.bytecode_row.unwrap()].offset,Some(0));}).unwrap();
        for (frame,method) in [(2,"main"),(1,"square")] {
            window.update(cx,|s,_,_|s.select_frame(frame)).unwrap();let mut selected=false;
            for _ in 0..200 {cx.background_executor().timer(Duration::from_millis(5)).await;selected=window.update(cx,|s,_,_|s.current_location.as_ref().is_some_and(|l|l.method==method)).unwrap();if selected{break;}}
            assert!(selected,"Frame selection did not update disassembly");
            window.update(cx,|s,_,_|assert_eq!(s.listing.rows[s.bytecode_row.unwrap()].offset,s.current_location.as_ref().unwrap().bci)).unwrap();
        }
        for panel in ["Watch","Locals","Output","Breakpoints"] {
            window.update(cx,|s,_,cx|{s.inspector_tab=panel.into();s.layout.activate(dock::Tab::from_label(panel).unwrap());cx.notify();}).unwrap();
            cx.background_executor().timer(Duration::from_millis(60)).await;
        }
        window.update(cx,|s,_,cx|{s.menu=Some("Control");cx.notify();}).unwrap();
        cx.background_executor().timer(Duration::from_millis(150)).await;
        window.update(cx,|s,_,cx|{s.menu=None;cx.notify();}).unwrap();
        // Exercise docking transitions without overwriting the user's saved layout.
        window.update(cx,|s,_,cx|{assert!(s.layout.move_tab(dock::Tab::Disassembly,3,dock::Edge::Center,None));assert!(s.layout.move_tab(dock::Tab::Disassembly,3,dock::Edge::Right,None));assert!(s.layout.validate());s.layout=dock::Layout::default();s.layout.activate(dock::Tab::Locals);cx.notify();}).unwrap();
        for action in ["setup","setup","console","console"] {
            window.update(cx,|s,_,cx|{s.act(action,cx);cx.notify();}).unwrap();
            cx.background_executor().timer(Duration::from_millis(200)).await;
        }
        window.update(cx,|s,_,cx|s.act("disasm",cx)).unwrap();
        let mut disassembled=false;
        for _ in 0..50 {
            cx.background_executor().timer(Duration::from_millis(100)).await;
            disassembled=window.update(cx,|s,_,_|s.text("javap").contains("invokestatic")).unwrap();
            if disassembled {break;}
        }
        assert!(disassembled,"Disassembly failed");
        window.update(cx,|s,_,cx|{s.act("end",cx);assert!(s.session.is_none());cx.quit();}).unwrap();
        std::fs::write("/tmp/jf-ui-smoke.txt","PASS: gutter add/remove/add, launch with breakpoint, locals, repeated stepping, bytecode synchronization, instruction stepping, docking, marker motion, changed-value feedback, panel animations, bytecode, end session\n").unwrap();
    }).detach();
}

/// Exercises the native pane against a real JVM and the built-in ptrace backend, with source/bytecode following.
pub fn run_native(window: WindowHandle<Debugger>, cx: &mut App) {
    let _ = std::fs::remove_file("/tmp/jf-native-ui-smoke.txt");
    cx.spawn(async move |cx| {
        cx.background_executor().timer(Duration::from_millis(100)).await;
        window.update(cx, |_, window, cx| window.dispatch_action(Box::new(Continue), cx)).unwrap();
        let mut paused = false;
        for _ in 0..300 {
            cx.background_executor().timer(Duration::from_millis(25)).await;
            paused = window.update(cx, |s, _, _| s.native.paused && s.native.snapshot.is_some()).unwrap();
            if paused { break; }
        }
        window.update(cx, |s, _, _| { assert!(paused, "Native launch failed: {}\n{}", s.native.message, s.log); assert!(s.layout.active_tabs().contains(&dock::Tab::NativeAssembly), "Run must show Native Assembly automatically"); }).unwrap();
        // Drive the icon actions through the same dispatcher as the live pane.
        let target = window.update(cx, |s, _, cx| {
            let snapshot = s.native.snapshot.as_ref().unwrap();
            let row = snapshot.instructions.iter().position(|i| i.address == snapshot.pc).unwrap();
            let target = snapshot.instructions[row + 1].address;
            s.native.selected_address = Some(target);
            s.act("native-breakpoint", cx); cx.notify(); target
        }).unwrap();
        let mut bound = false;
        for _ in 0..200 {
            cx.background_executor().timer(Duration::from_millis(10)).await;
            bound = window.update(cx, |s, _, _| s.native.bindings.iter().any(|b| b.bound && b.source.is_none() && b.addresses.contains(&target))).unwrap();
            if bound { break; }
        }
        window.update(cx, |s, _, cx| { assert!(bound, "Instruction breakpoint did not bind"); s.act("native-run-to", cx); cx.notify(); }).unwrap();
        let mut reached = false;
        for _ in 0..200 {
            cx.background_executor().timer(Duration::from_millis(10)).await;
            reached = window.update(cx, |s, _, _| s.native.paused && s.native.snapshot.as_ref().is_some_and(|p| p.pc == target)).unwrap();
            if reached { break; }
        }
        window.update(cx, |s, _, cx| {
            assert!(reached, "Run-to icon did not reach selected instruction: {}", s.native.message);
            s.act("native-breakpoint", cx);
            s.act("native-methods", cx); assert!(s.native.methods_open); cx.notify();
        }).unwrap();
        cx.background_executor().timer(Duration::from_millis(100)).await;
        window.update(cx, |s, _, cx| {
            assert!(!s.native.catalog.versions.is_empty());
            s.act("native-methods", cx); assert!(!s.native.methods_open); cx.notify();
        }).unwrap();
        let mut source_mapped = window.update(cx, |s, _, _| s.current_location.is_some()).unwrap();
        for action in ["stepi"; 8] {
            let (generation, pc) = window.update(cx, |s, _, cx| {
                let state = (s.pause_generation, s.native.snapshot.as_ref().unwrap().pc);
                s.act(action, cx); cx.notify(); state
            }).unwrap();
            let mut done = false;
            for _ in 0..200 {
                cx.background_executor().timer(Duration::from_millis(10)).await;
                done = window.update(cx, |s, _, _| s.pause_generation > generation && s.native.paused).unwrap();
                if done { break; }
            }
            source_mapped |= window.update(cx, |s, _, _| {
                assert!(done, "Native step stalled: {}\n{}", s.native.message, s.log);
                let snapshot = s.native.snapshot.as_ref().unwrap();
                assert_ne!(snapshot.pc, pc);
                assert!(snapshot.instructions.iter().any(|i| i.address == snapshot.pc));
                if let Some(location) = &s.current_location {
                    assert_eq!(s.current_line, Some(location.line));
                    if let Some(row) = s.bytecode_row { assert_eq!(s.listing.rows[row].offset, location.bci); }
                    true
                } else { false }
            }).unwrap();
        }
        window.update(cx, |s, _, _| assert!(source_mapped, "Native steps never mapped to Java source: {:?}\n{}", s.native.snapshot, s.log)).unwrap();
        window.update(cx, |s, _, cx| { s.set_text_zoom(1.3, cx); }).unwrap();
        cx.background_executor().timer(Duration::from_millis(150)).await;
        window.update(cx, |s, _, cx| {
            s.set_text_zoom(1., cx);
            assert!(s.layout.move_tab(dock::Tab::NativeAssembly, 3, dock::Edge::Right, None));
            assert!(s.layout.validate()); cx.notify();
        }).unwrap();
        cx.background_executor().timer(Duration::from_millis(150)).await;
        window.update(cx, |s, _, cx| { s.act("cont", cx); cx.notify(); }).unwrap();
        let mut finished = false;
        for _ in 0..300 {
            cx.background_executor().timer(Duration::from_millis(25)).await;
            finished = window.update(cx, |s, _, _| s.native.finished && s.native.session.is_none()).unwrap();
            if finished { break; }
        }
        window.update(cx, |s, window, cx| {
            assert!(finished, "Native target did not reach the finished state: {}\n{}", s.native.message, s.log);
            assert!(!s.native.code.is_empty(), "Finished state should preserve code for inspection");
            window.dispatch_action(Box::new(Continue), cx);
        }).unwrap();
        let mut restarted = false;
        for _ in 0..300 {
            cx.background_executor().timer(Duration::from_millis(25)).await;
            restarted = window.update(cx, |s, _, _| s.native.paused && !s.native.finished && s.native.session.is_some()).unwrap();
            if restarted { break; }
        }
        window.update(cx, |s, _, cx| {
            assert!(restarted, "Run did not restart the finished target: {}\n{}", s.native.message, s.log);
            s.act("end", cx); assert!(s.native.session.is_none()); cx.quit();
        }).unwrap();
        std::fs::write("/tmp/jf-native-ui-smoke.txt", "PASS: native launch, breakpoint and run-to icon actions, method browser, live instruction pointer, CPU instruction stepping, source and bytecode mapping, registers, zoom, docking, restart and session shutdown\n").unwrap();
    }).detach();
}

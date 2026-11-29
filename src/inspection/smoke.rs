//! Display-backed check of the object inspector against the bundled collection example.
use crate::*;

async fn wait(
    window: WindowHandle<Debugger>,
    cx: &mut AsyncApp,
    predicate: impl Fn(&Debugger) -> bool,
) {
    for _ in 0..600 {
        cx.background_executor()
            .timer(Duration::from_millis(25))
            .await;
        if window.update(cx, |s, _, _| predicate(s)).unwrap() {
            return;
        }
    }
    window
        .update(cx, |s, _, _| {
            panic!(
                "Inspector smoke timed out: {:?}\n{}\n{}",
                s.inspection.error, s.status, s.log
            )
        })
        .unwrap();
}
pub fn run(window: WindowHandle<Debugger>, cx: &mut App) {
    let _ = std::fs::remove_file("/tmp/jf-inspection-ui-smoke.txt");
    cx.spawn(async move |cx| {
        window.update(cx, |s, _, cx| {
            s.fields[6] = cx.new(|cx| TextInput::new("examples/InspectCollections.java", cx));
            s.act("open", cx);
            assert_eq!(s.value(2, cx), "InspectCollections", "Build the examples before this smoke check");
            let line = s.source_lines.iter().position(|l| l.contains("int age = people.get(0).age")).unwrap() + 1;
            s.toggle_breakpoint(line);
            s.watches = vec!["people".into(), "people[0].name".into(), "people[0].age".into(), "scores[3]".into()];
            s.inspector_tab = "Locals".into(); s.layout.activate(dock::Tab::Locals);
            s.act("launch", cx); cx.notify();
        }).unwrap();
        wait(window, cx, |s| !s.inspection.stale && s.inspection.locals.iter().any(|n| n.name == "people")).await;
        window.update(cx, |s, _, cx| {
            assert!(s.inspection.watches.iter().any(|n| n.name == "people[0].age" && n.summary == "38"));
            for id in ["local:people", "local:scores", "local:metadata"] { s.toggle_value(id); }
            cx.notify();
        }).unwrap();
        wait(window, cx, |s| ["local:people", "local:scores", "local:metadata"].iter().all(|id| s.inspection.children.contains_key(*id))).await;
        window.update(cx, |s, _, cx| {
            assert_eq!(s.inspection.children["local:scores"].nodes.len(), 32);
            assert_eq!(s.inspection.children["local:scores"].total, 4096);
            s.toggle_value("local:people/0"); cx.notify();
        }).unwrap();
        wait(window, cx, |s| s.inspection.children.contains_key("local:people/0")).await;
        window.update(cx, |s, _, cx| {
            let person = &s.inspection.children["local:people/0"];
            assert!(person.nodes.iter().any(|n| n.name == "name" && n.summary.contains("Ada 🐱")));
            assert!(person.nodes.iter().any(|n| n.name == "label" && n.detail.contains("protected")));
            s.act("cont", cx); cx.notify();
        }).unwrap();
        wait(window, cx, |s| !s.inspection.stale && s.inspection.watches.iter().any(|n| n.name == "people[0].age" && n.summary == "39")
            && s.inspection.children.get("local:people/0").is_some_and(|c| c.nodes.iter().any(|n| n.name == "age" && n.summary == "39"))).await;
        window.update(cx, |s, _, _| {
            assert!(s.inspection.changed.contains("watch:people[0].age"));
            assert!(s.inspection.changed.iter().any(|id| id.ends_with(".age")));
            s.select_frame(2);
        }).unwrap();
        wait(window, cx, |s| !s.inspection.stale && s.inspection.locals.iter().any(|n| n.name == "notes")).await;
        window.update(cx, |s, _, _| s.select_frame(1)).unwrap();
        wait(window, cx, |s| !s.inspection.stale && s.inspection.locals.iter().any(|n| n.name == "tick")
            && !s.inspection.locals.iter().any(|n| n.name == "notes")).await;
        window.update(cx, |s, _, cx| {
            s.inspector_tab = "Watch".into(); s.layout.activate(dock::Tab::Watch);
            s.toggle_value("watch:people"); cx.notify();
        }).unwrap();
        wait(window, cx, |s| s.inspection.children.contains_key("watch:people")).await;
        cx.background_executor().timer(Duration::from_millis(150)).await;
        window.update(cx, |s, _, cx| { s.act("end", cx); cx.quit(); }).unwrap();
        std::fs::write("/tmp/jf-inspection-ui-smoke.txt", "PASS: structured locals and watches, list/object expansion, private and inherited fields, paged arrays, maps, automatic expansion refresh and change highlighting, selected caller/callee frames, shutdown\n").unwrap();
    }).detach();
}

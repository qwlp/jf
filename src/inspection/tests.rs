use super::*;
use crate::{backend::Session, jdk};
use std::time::{Duration, Instant};

fn command(session: &Session, text: &str) -> String {
    session.send(text);
    let deadline = Instant::now() + Duration::from_secs(20);
    let execution = ["run", "cont", "next", "step", "step up", "stepi"].contains(&text);
    let mut stopped = !execution;
    loop {
        let reply = session
            .rx
            .recv_timeout(deadline.saturating_duration_since(Instant::now()))
            .unwrap();
        if reply.command == "@state" {
            let state: crate::backend::State = serde_json::from_str(&reply.text).unwrap();
            assert_ne!(state.kind, "error", "JDI error for {text}");
            if state.kind == "paused" {
                stopped = true;
            }
        }
        if reply.command == text && stopped {
            return reply.text;
        }
    }
}
fn response(session: &Session, request: transport::Request) -> Response {
    session.inspect_values(request);
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        let reply = session
            .rx
            .recv_timeout(deadline.saturating_duration_since(Instant::now()))
            .unwrap();
        if reply.command == "@inspect" {
            let result: Response = serde_json::from_str(&reply.text).expect(&reply.text);
            assert!(result.error.is_none(), "{}", reply.text);
            return result;
        }
    }
}
fn children(session: &Session, id: &str, start: usize) -> Response {
    response(
        session,
        transport::Request {
            epoch: 1,
            thread: "main".into(),
            frame: 0,
            id: id.into(),
            start,
            watches: None,
            visualize: false,
        },
    )
}
#[test]
fn live_structured_objects_collections_paging_cycles_and_read_only_watches() {
    let directory =
        std::env::temp_dir().join(format!("jf-inspection-probe-{}", std::process::id()));
    std::fs::create_dir_all(&directory).unwrap();
    let source = directory.join("InspectorProbe.java");
    std::fs::write(&source, r#"import java.util.*;
public class InspectorProbe {
 static int sideEffects;
 static class Base { protected int inherited = 7; }
 static class Person extends Base {
  private String name = "Ada 🐱";
  int age = 37;
  Person friend = this;
  public String toString() { sideEffects++; throw new AssertionError("toString invoked"); }
 }
 public static void main(String[] args) {
  Person person = new Person();
  ArrayList<Object> list = new ArrayList<>(); list.add("hello"); list.add(42); list.add(person); list.add(null);
  int[] numbers = new int[10000]; for (int i=0; i<numbers.length; i++) numbers[i] = i * 3;
  Map<String,Object> map = new LinkedHashMap<>(); map.put("person", person); map.put("array", numbers); map.put(null, null);
  LinkedList<Object> linked = new LinkedList<>(list);
  List<String> immutable = List.of("a", "b", "c");
  List<String> one = List.of("only");
  Optional<Person> optional = Optional.of(person);
  Set<String> set = new LinkedHashSet<>(List.of("red", "green"));
  System.out.println(numbers.length); // BREAK
  person.age++;
  System.out.println(sideEffects);
  nested(person);
 }
 static void nested(Person parameter) { System.out.println(parameter.age); }
}
"#).unwrap();
    let jdk = jdk::select(".", "", 17).unwrap();
    assert!(
        jdk.command("javac")
            .arg("-g")
            .arg(&source)
            .status()
            .unwrap()
            .success()
    );
    let classpath = directory.to_string_lossy();
    let session = Session::start(&classpath, &classpath, "InspectorProbe", false).unwrap();
    session.send("stop at InspectorProbe:21");
    let stopped = command(&session, "run");
    assert!(stopped.contains("Breakpoint hit"), "{stopped}");
    let snapshot = response(
        &session,
        transport::Request {
            epoch: 1,
            thread: "main".into(),
            frame: 0,
            id: String::new(),
            start: 0,
            watches: Some(vec![
                "person.age".into(),
                "numbers.length".into(),
                "numbers[4]".into(),
                "sideEffects".into(),
                "person.toString()".into(),
                "list[2].name".into(),
            ]),
            visualize: false,
        },
    );
    assert!(
        snapshot.locals.iter().any(|n| n.name == "list"
            && n.type_name == "java.util.ArrayList"
            && n.count == Some(4))
    );
    assert_eq!(
        snapshot
            .watches
            .iter()
            .find(|n| n.name == "person.age")
            .unwrap()
            .summary,
        "37"
    );
    assert_eq!(
        snapshot
            .watches
            .iter()
            .find(|n| n.name == "numbers.length")
            .unwrap()
            .summary,
        "10000"
    );
    assert_eq!(
        snapshot
            .watches
            .iter()
            .find(|n| n.name == "numbers[4]")
            .unwrap()
            .summary,
        "12"
    );
    assert_eq!(
        snapshot
            .watches
            .iter()
            .find(|n| n.name == "sideEffects")
            .unwrap()
            .summary,
        "0"
    );
    assert_eq!(
        snapshot
            .watches
            .iter()
            .find(|n| n.name == "person.toString()")
            .unwrap()
            .kind,
        "error"
    );
    assert!(
        snapshot
            .watches
            .iter()
            .find(|n| n.name == "list[2].name")
            .unwrap()
            .summary
            .contains("Ada 🐱")
    );
    let list = children(&session, "local:list", 0);
    assert_eq!(list.total, 4);
    assert_eq!(
        list.nodes.iter().find(|n| n.name == "[0]").unwrap().summary,
        "\"hello\""
    );
    assert_eq!(
        list.nodes.iter().find(|n| n.name == "[1]").unwrap().summary,
        "42"
    );
    assert_eq!(
        list.nodes.iter().find(|n| n.name == "[3]").unwrap().kind,
        "null"
    );
    assert!(list.nodes.iter().any(|n| n.name == "Fields"));
    let person = children(&session, "local:person", 0);
    assert!(
        person.nodes.iter().any(|n| n.name == "name"
            && n.summary.contains("Ada 🐱")
            && n.detail.contains("private"))
    );
    assert!(
        person
            .nodes
            .iter()
            .any(|n| n.name == "inherited" && n.summary == "7")
    );
    assert!(
        person
            .nodes
            .iter()
            .any(|n| n.name == "friend" && n.kind == "reference" && !n.expandable)
    );
    let page = children(&session, "local:numbers", 0);
    assert_eq!(page.nodes.len(), 32);
    assert_eq!(page.total, 10000);
    assert_eq!(page.next, 32);
    let next = children(&session, "local:numbers", 32);
    assert_eq!(next.nodes[0].name, "[32]");
    assert_eq!(next.nodes[0].summary, "96");
    let map = children(&session, "local:map", 0);
    assert_eq!(map.total, 3);
    let entry = map
        .nodes
        .iter()
        .find(|n| n.summary.starts_with("\"person\" →"))
        .unwrap();
    let fields = children(&session, &entry.id, 0);
    assert_eq!(fields.nodes[0].name, "key");
    assert_eq!(fields.nodes[1].type_name, "InspectorProbe$Person");
    assert_eq!(children(&session, "local:linked", 0).total, 4);
    assert_eq!(children(&session, "local:immutable", 0).total, 3);
    assert_eq!(children(&session, "local:one", 0).total, 1);
    assert_eq!(
        children(&session, "local:optional", 0).nodes[0].name,
        "value"
    );
    assert_eq!(children(&session, "local:set", 0).total, 2);
    command(&session, "next");
    command(&session, "next");
    let snapshot = response(
        &session,
        transport::Request {
            epoch: 2,
            thread: "main".into(),
            frame: 0,
            id: String::new(),
            start: 0,
            watches: Some(vec!["person.age".into(), "sideEffects".into()]),
            visualize: false,
        },
    );
    assert_eq!(snapshot.watches[0].summary, "38");
    assert_eq!(
        snapshot.watches[1].summary, "0",
        "Inspection invoked user code"
    );
    command(&session, "stop in InspectorProbe.nested");
    command(&session, "cont");
    let callee = response(
        &session,
        transport::Request {
            epoch: 3,
            thread: "main".into(),
            frame: 0,
            id: String::new(),
            start: 0,
            watches: Some(vec!["parameter.age".into()]),
            visualize: false,
        },
    );
    assert_eq!(callee.watches[0].summary, "38");
    let caller = response(
        &session,
        transport::Request {
            epoch: 4,
            thread: "main".into(),
            frame: 1,
            id: String::new(),
            start: 0,
            watches: Some(vec!["person.age".into()]),
            visualize: false,
        },
    );
    assert_eq!(caller.watches[0].summary, "38");
    assert!(caller.locals.iter().any(|n| n.name == "list"));
    drop(session);
    std::fs::remove_dir_all(directory).unwrap();
}

#[test]
fn stale_responses_cannot_replace_a_new_frame() {
    let mut state = State::default();
    let old = state.begin("main".into());
    let current = state.begin("main".into());
    state.apply(Response {
        epoch: old,
        locals: vec![Node {
            name: "stale".into(),
            ..Default::default()
        }],
        kind: "snapshot".into(),
        ..Default::default()
    });
    assert!(state.locals.is_empty());
    state.apply(Response {
        epoch: current,
        locals: vec![Node {
            name: "current".into(),
            ..Default::default()
        }],
        kind: "snapshot".into(),
        ..Default::default()
    });
    assert_eq!(state.locals[0].name, "current");
}

mod ui {
    use crate::inspection::{Children, Node};
    use crate::*;
    use ::core::prelude::v1::test;

    #[gpui::test]
    fn object_tree_expands_collapses_and_removes_watches(cx: &mut TestAppContext) {
        cx.update(|cx| cx.set_global(Theme::load(None)));
        let (view, cx) = cx.add_window_view(|_, cx| {
            let mut s = Debugger::new(cx);
            s.layout_path = None;
            s.inspector_tab = "Locals".into();
            s.layout.activate(dock::Tab::Locals);
            s.inspection.locals = vec![Node {
                id: "local:people".into(),
                name: "people".into(),
                type_name: "java.util.ArrayList".into(),
                summary: "1 items".into(),
                kind: "list".into(),
                expandable: true,
                ..Default::default()
            }];
            s.inspection.children.insert(
                "local:people".into(),
                Children {
                    nodes: vec![Node {
                        id: "local:people/0".into(),
                        name: "[0]".into(),
                        type_name: "Person".into(),
                        summary: "Person #42".into(),
                        kind: "object".into(),
                        expandable: true,
                        ..Default::default()
                    }],
                    next: 1,
                    total: 1,
                    error: None,
                },
            );
            s.inspection.children.insert(
                "local:people/0".into(),
                Children {
                    nodes: vec![Node {
                        id: "local:people/0/age".into(),
                        name: "age".into(),
                        type_name: "int".into(),
                        summary: "37".into(),
                        kind: "number".into(),
                        ..Default::default()
                    }],
                    next: 1,
                    total: 1,
                    error: None,
                },
            );
            s
        });
        cx.run_until_parked();
        let root = cx.debug_bounds("inspect-local:people").unwrap().center();
        cx.simulate_mouse_down(root, MouseButton::Left, Modifiers::default());
        cx.simulate_mouse_up(root, MouseButton::Left, Modifiers::default());
        cx.run_until_parked();
        let object = cx.debug_bounds("inspect-local:people/0").unwrap().center();
        cx.simulate_mouse_down(object, MouseButton::Left, Modifiers::default());
        cx.simulate_mouse_up(object, MouseButton::Left, Modifiers::default());
        cx.run_until_parked();
        let field = cx.debug_bounds("inspect-local:people/0/age").unwrap();
        assert_eq!(field.size.height, px(28.));
        let root = cx.debug_bounds("inspect-local:people").unwrap().center();
        cx.simulate_mouse_down(root, MouseButton::Left, Modifiers::default());
        cx.simulate_mouse_up(root, MouseButton::Left, Modifiers::default());
        cx.run_until_parked();
        view.update(cx, |s, _| {
            assert!(!s.inspection.expanded.contains("local:people"))
        });
        view.update(cx, |s, cx| {
            s.inspector_tab = "Watch".into();
            s.layout.activate(dock::Tab::Watch);
            s.watches = vec!["person.age".into()];
            s.inspection.watches = vec![Node {
                id: "watch:person.age".into(),
                name: "person.age".into(),
                summary: "37".into(),
                type_name: "int".into(),
                ..Default::default()
            }];
            cx.notify();
        });
        cx.run_until_parked();
        let remove = cx.debug_bounds("inspect-remove-watch-0").unwrap().center();
        cx.simulate_mouse_down(remove, MouseButton::Left, Modifiers::default());
        cx.simulate_mouse_up(remove, MouseButton::Left, Modifiers::default());
        cx.run_until_parked();
        view.update(cx, |s, _| assert!(s.watches.is_empty()));
    }
}

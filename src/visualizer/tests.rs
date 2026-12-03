use super::*;
use crate::{backend::Session, inspection::transport};
use std::time::{Duration, Instant};

#[test]
fn bst_layout_respects_left_and_right_slots() {
    let graph = VizGraph {
        layout: "tree".into(),
        root_id: Some(1),
        nodes: vec![
            VizNode {
                object_id: 1,
                label: "10".into(),
                ..Default::default()
            },
            VizNode {
                object_id: 2,
                label: "5".into(),
                ..Default::default()
            },
            VizNode {
                object_id: 3,
                label: "20".into(),
                ..Default::default()
            },
            VizNode {
                object_id: 4,
                label: "25".into(),
                ..Default::default()
            },
        ],
        edges: vec![
            VizEdge {
                from: 1,
                to: 2,
                label: "L".into(),
                slot: "left".into(),
                back_edge: false,
            },
            VizEdge {
                from: 1,
                to: 3,
                label: "R".into(),
                slot: "right".into(),
                back_edge: false,
            },
            VizEdge {
                from: 3,
                to: 4,
                label: "R".into(),
                slot: "right".into(),
                back_edge: false,
            },
        ],
        truncated: false,
    };
    let l = layout::compute_layout(&graph);
    assert_eq!(l.nodes.len(), 4);
    let root = l.nodes[&1];
    let left = l.nodes[&2];
    let right = l.nodes[&3];
    let right_right = l.nodes[&4];
    assert!(left.center_x() < root.center_x());
    assert!(right.center_x() > root.center_x());
    assert!(right_right.center_x() > right.center_x());
    assert!(left.y > root.y);
    assert!(right_right.y > right.y);
}

#[test]
fn camera_round_trip_and_zoom_anchor() {
    let mut cam = Camera::default();
    let (sx, sy) = cam.screen_from_canvas(800.0, 600.0, 120.0, -45.0);
    let (cx, cy) = cam.canvas_from_screen(800.0, 600.0, sx, sy);
    assert!((cx - 120.0).abs() < 1e-3);
    assert!((cy + 45.0).abs() < 1e-3);

    let (before_x, before_y) = cam.canvas_from_screen(800.0, 600.0, 260.0, 180.0);
    cam.zoom_at(800.0, 600.0, 260.0, 180.0, 1.5);
    let (after_x, after_y) = cam.canvas_from_screen(800.0, 600.0, 260.0, 180.0);
    assert!((before_x - after_x).abs() < 1e-3);
    assert!((before_y - after_y).abs() < 1e-3);
}

#[test]
fn step_diff_detects_added_and_modified_values() {
    let mut state = State::default();
    state.pin("local:arr".into(), "arr".into());
    state.on_new_epoch(1);
    state.apply(VizResponse {
        epoch: 1,
        kind: "visualize".into(),
        id: "local:arr".into(),
        active_view: "sequence".into(),
        sequence: Some(VizSequence {
            items: vec![
                VizSeqItem {
                    index: 0,
                    value: "10".into(),
                    ..Default::default()
                },
                VizSeqItem {
                    index: 1,
                    value: "20".into(),
                    ..Default::default()
                },
            ],
            total: 2,
            truncated: false,
        }),
        ..Default::default()
    });
    assert_eq!(state.seq_diff("local:arr", 0, "10"), DiffKind::Unchanged);

    state.on_new_epoch(2);
    state.apply(VizResponse {
        epoch: 2,
        kind: "visualize".into(),
        id: "local:arr".into(),
        active_view: "sequence".into(),
        sequence: Some(VizSequence {
            items: vec![
                VizSeqItem {
                    index: 0,
                    value: "10".into(),
                    ..Default::default()
                },
                VizSeqItem {
                    index: 1,
                    value: "99".into(),
                    ..Default::default()
                },
                VizSeqItem {
                    index: 2,
                    value: "30".into(),
                    ..Default::default()
                },
            ],
            total: 3,
            truncated: false,
        }),
        ..Default::default()
    });
    assert_eq!(state.seq_diff("local:arr", 0, "10"), DiffKind::Unchanged);
    assert_eq!(state.seq_diff("local:arr", 1, "99"), DiffKind::Modified);
    assert_eq!(state.seq_diff("local:arr", 2, "30"), DiffKind::Added);
}

fn jdi_command(session: &Session, cmd: &str) -> String {
    session.send(cmd);
    let deadline = Instant::now() + Duration::from_secs(20);
    let execution = ["run", "cont", "next", "step", "step up", "stepi"].contains(&cmd);
    let mut stopped = !execution;
    loop {
        let reply = session
            .rx
            .recv_timeout(deadline.saturating_duration_since(Instant::now()))
            .expect("JDI command timed out");
        if reply.command == "@state" {
            let state: crate::backend::State = serde_json::from_str(&reply.text).unwrap();
            assert_ne!(state.kind, "error", "JDI error for {cmd}");
            if state.kind == "paused" {
                stopped = true;
            }
        }
        if reply.command == cmd && stopped {
            return reply.text;
        }
    }
}

fn jdi_snapshot(session: &Session, epoch: u64) {
    session.inspect_values(transport::Request {
        epoch,
        thread: "main".into(),
        frame: 0,
        id: String::new(),
        start: 0,
        watches: Some(vec![]),
        visualize: false,
    });
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let reply = session
            .rx
            .recv_timeout(deadline.saturating_duration_since(Instant::now()))
            .expect("snapshot timed out");
        if reply.command == "@inspect" {
            return;
        }
    }
}

fn jdi_visualize(session: &Session, epoch: u64, id: &str, mode: &str) -> VizResponse {
    session.inspect_values(transport::Request {
        epoch,
        thread: "main".into(),
        frame: 0,
        id: id.into(),
        start: 128,
        watches: Some(vec![mode.into()]),
        visualize: true,
    });
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let reply = session
            .rx
            .recv_timeout(deadline.saturating_duration_since(Instant::now()))
            .expect("visualize timed out");
        if reply.command == "@visualize" {
            let resp: VizResponse = serde_json::from_str(&reply.text).expect(&reply.text);
            assert!(resp.error.is_none(), "{}", reply.text);
            return resp;
        }
    }
}

#[test]
fn live_visualizes_arrays_maps_treemap_bst_heap_and_cyclic_list() {
    let dir = std::env::temp_dir().join(format!("jf-viz-probe-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let source = dir.join("VizProbe.java");
    std::fs::write(
        &source,
        r#"import java.util.*;
public class VizProbe {
    static class Book {
        int id;
        String title;
        Book(int id, String title) { this.id = id; this.title = title; }
    }
    static class BSTNode {
        Book data;
        BSTNode left, right;
        BSTNode(Book d) { this.data = d; }
    }
    static class ListNode {
        String label;
        ListNode next;
        ListNode(String l) { this.label = l; }
    }
    public static void main(String[] args) {
        int[] arr = {10, 20, 30, 40};
        int i = 2;
        Map<String, Integer> map = new HashMap<>();
        map.put("alpha", 1);
        map.put("beta", 2);
        TreeMap<Integer, String> treeMap = new TreeMap<>();
        treeMap.put(20, "twenty");
        treeMap.put(10, "ten");
        treeMap.put(30, "thirty");
        BSTNode bst = new BSTNode(new Book(50, "Dune"));
        bst.left = new BSTNode(new Book(25, "Neuromancer"));
        bst.right = new BSTNode(new Book(75, "Foundation"));
        ListNode head = new ListNode("A");
        head.next = new ListNode("B");
        head.next.next = head; // cycle!
        PriorityQueue<Integer> heap = new PriorityQueue<>(List.of(9, 3, 7, 1));
        arr[2] = 99;
        System.out.println(arr[2] + i + map.size() + treeMap.size() + bst.data.id + head.label.length() + heap.size());
    }
}
"#,
    )
    .unwrap();
    let jdk = crate::jdk::select("", "VizProbe", 17).unwrap();
    assert!(
        jdk.command("javac")
            .args(["-g", "-d"])
            .arg(&dir)
            .arg(&source)
            .status()
            .unwrap()
            .success()
    );
    let cp = dir.to_string_lossy();
    let session = Session::start(&cp, &cp, "VizProbe", false).unwrap();
    session.send("stop at VizProbe:35");
    let stopped = jdi_command(&session, "run");
    assert!(stopped.contains("Breakpoint hit"), "{stopped}");
    jdi_snapshot(&session, 1);

    // 1. Array + frame index variables
    let arr_viz = jdi_visualize(&session, 1, "local:arr", "auto");
    assert_eq!(arr_viz.active_view, "sequence");
    assert_eq!(arr_viz.sequence.as_ref().unwrap().items.len(), 4);
    assert_eq!(arr_viz.sequence.as_ref().unwrap().items[2].value, "30");
    assert!(arr_viz.frame_ints.iter().any(|f| f.name == "i" && f.value == 2));

    // 2. HashMap table + buckets
    let map_table = jdi_visualize(&session, 1, "local:map", "table");
    assert_eq!(map_table.active_view, "table");
    assert_eq!(map_table.table.as_ref().unwrap().entries.len(), 2);
    let map_buckets = jdi_visualize(&session, 1, "local:map", "buckets");
    assert_eq!(map_buckets.active_view, "buckets");
    assert!(map_buckets.buckets.as_ref().unwrap().capacity >= 2);
    assert!(!map_buckets.buckets.as_ref().unwrap().buckets.is_empty());

    // 3. TreeMap as Red-Black Tree
    let tm_viz = jdi_visualize(&session, 1, "local:treeMap", "auto");
    assert_eq!(tm_viz.active_view, "tree");
    let tm_graph = tm_viz.graph.as_ref().unwrap();
    assert_eq!(tm_graph.nodes.len(), 3);
    assert!(tm_graph.nodes.iter().any(|n| n.color == "black" || n.color == "red"));

    // 4. Custom BST auto-detection + smart payload peeking + expandable nested Book field
    let bst_viz = jdi_visualize(&session, 1, "local:bst", "auto");
    assert_eq!(bst_viz.active_view, "tree");
    let bst_graph = bst_viz.graph.as_ref().unwrap();
    assert_eq!(bst_graph.nodes.len(), 3);
    assert!(bst_graph.edges.iter().any(|e| e.slot == "left"));
    assert!(bst_graph.edges.iter().any(|e| e.slot == "right"));
    let root_node = bst_graph
        .nodes
        .iter()
        .find(|n| Some(n.object_id) == bst_graph.root_id)
        .unwrap();
    assert!(
        root_node.label.contains("50") && root_node.label.contains("Dune"),
        "expected peeked Book label, got: {}",
        root_node.label
    );
    let data_field = root_node
        .fields
        .iter()
        .find(|f| f.name == "data")
        .unwrap();
    assert!(data_field.expandable);
    assert!(data_field.object_id.is_some());
    assert!(data_field.preview.iter().any(|pf| pf.name == "title" && pf.value == "\"Dune\""));

    // 5. Cyclic custom LinkedList detection
    let list_viz = jdi_visualize(&session, 1, "local:head", "auto");
    assert_eq!(list_viz.active_view, "linked");
    let list_graph = list_viz.graph.as_ref().unwrap();
    assert_eq!(list_graph.nodes.len(), 2);
    assert!(list_graph.edges.iter().any(|e| e.back_edge));

    // 6. PriorityQueue as binary heap tree
    let heap_viz = jdi_visualize(&session, 1, "local:heap", "auto");
    assert_eq!(heap_viz.active_view, "tree");
    assert_eq!(heap_viz.graph.as_ref().unwrap().nodes.len(), 4);

    // 7. Step once and confirm live diff sees arr[2] change from 30 -> 99
    let mut state = State::default();
    state.pin("local:arr".into(), "arr".into());
    state.on_new_epoch(1);
    state.apply(arr_viz);
    jdi_command(&session, "next");
    jdi_snapshot(&session, 2);
    let arr_after = jdi_visualize(&session, 2, "local:arr", "auto");
    state.on_new_epoch(2);
    state.apply(arr_after);
    assert_eq!(state.seq_diff("local:arr", 2, "99"), DiffKind::Modified);

    drop(session);
    std::fs::remove_dir_all(dir).unwrap();
}

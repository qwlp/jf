use super::{VizEdge, VizGraph};
use std::collections::{BTreeMap, BTreeSet, VecDeque};

pub const NODE_W: f32 = 136.0;
pub const NODE_H: f32 = 54.0;
pub const NODE_W_EXPANDED: f32 = 176.0;
pub const NODE_H_EXPANDED: f32 = 104.0;
pub const H_GAP: f32 = 34.0;
pub const V_GAP: f32 = 64.0;

#[derive(Clone, Copy, Debug, Default)]
pub struct NodeRect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl NodeRect {
    pub fn center_x(&self) -> f32 {
        self.x + self.w * 0.5
    }
    pub fn center_y(&self) -> f32 {
        self.y + self.h * 0.5
    }
    pub fn bottom_y(&self) -> f32 {
        self.y + self.h
    }
    pub fn right_x(&self) -> f32 {
        self.x + self.w
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Bounds {
    pub min_x: f32,
    pub min_y: f32,
    pub max_x: f32,
    pub max_y: f32,
}

#[derive(Clone, Debug, Default)]
pub struct GraphLayout {
    pub nodes: BTreeMap<u64, NodeRect>,
    pub bounds: Bounds,
}

pub fn compute_layout(graph: &VizGraph) -> GraphLayout {
    compute_layout_sized(graph, NODE_W, NODE_H)
}

pub fn compute_layout_sized(graph: &VizGraph, node_w: f32, node_h: f32) -> GraphLayout {
    if graph.nodes.is_empty() {
        return GraphLayout::default();
    }
    let positions = match graph.layout.as_str() {
        "linked" => layout_linked(graph, node_w, node_h),
        "tree" => layout_tree(graph, node_w, node_h),
        _ => layout_layered(graph, node_w, node_h),
    };
    let mut bounds = Bounds {
        min_x: f32::INFINITY,
        min_y: f32::INFINITY,
        max_x: f32::NEG_INFINITY,
        max_y: f32::NEG_INFINITY,
    };
    for rect in positions.values() {
        bounds.min_x = bounds.min_x.min(rect.x);
        bounds.min_y = bounds.min_y.min(rect.y);
        bounds.max_x = bounds.max_x.max(rect.right_x());
        bounds.max_y = bounds.max_y.max(rect.bottom_y());
    }
    if !bounds.min_x.is_finite() {
        bounds = Bounds::default();
    }
    GraphLayout {
        nodes: positions,
        bounds,
    }
}

fn layout_linked(graph: &VizGraph, node_w: f32, node_h: f32) -> BTreeMap<u64, NodeRect> {
    let mut out = BTreeMap::new();
    let step_x = node_w + 52.0;
    let mut visited = BTreeSet::new();
    let mut order = Vec::with_capacity(graph.nodes.len());

    let mut next_map: BTreeMap<u64, Vec<u64>> = BTreeMap::new();
    for e in &graph.edges {
        if !e.back_edge {
            next_map.entry(e.from).or_default().push(e.to);
        }
    }

    if let Some(root) = graph.root_id {
        let mut cur = Some(root);
        while let Some(id) = cur {
            if !visited.insert(id) {
                break;
            }
            order.push(id);
            cur = next_map
                .get(&id)
                .and_then(|targets| targets.iter().copied().find(|t| !visited.contains(t)));
        }
    }
    for n in &graph.nodes {
        if visited.insert(n.object_id) {
            order.push(n.object_id);
        }
    }

    for (i, id) in order.into_iter().enumerate() {
        out.insert(
            id,
            NodeRect {
                x: i as f32 * step_x,
                y: 0.0,
                w: node_w,
                h: node_h,
            },
        );
    }
    out
}

fn layout_tree(graph: &VizGraph, node_w: f32, node_h: f32) -> BTreeMap<u64, NodeRect> {
    let Some(root) = graph.root_id.or_else(|| graph.nodes.first().map(|n| n.object_id)) else {
        return BTreeMap::new();
    };
    let has_binary_slots = graph
        .edges
        .iter()
        .any(|e| e.slot == "left" || e.slot == "right");

    let mut children: BTreeMap<u64, Vec<&VizEdge>> = BTreeMap::new();
    for e in &graph.edges {
        if !e.back_edge {
            children.entry(e.from).or_default().push(e);
        }
    }

    let mut out = BTreeMap::new();
    let mut placed = BTreeSet::new();

    if has_binary_slots {
        let mut widths: BTreeMap<u64, f32> = BTreeMap::new();
        let mut visiting = BTreeSet::new();
        measure_binary(root, &children, node_w, &mut widths, &mut visiting);
        place_binary(root, 0.0, 0.0, node_w, node_h, &children, &widths, &mut placed, &mut out);
    } else {
        let mut widths: BTreeMap<u64, f32> = BTreeMap::new();
        let mut visiting = BTreeSet::new();
        measure_nary(root, &children, node_w, &mut widths, &mut visiting);
        place_nary(root, 0.0, 0.0, node_w, node_h, &children, &widths, &mut placed, &mut out);
    }

    // Place any disconnected nodes cleanly below.
    let mut extra_x = 0.0;
    let max_y = out
        .values()
        .map(|r| r.bottom_y())
        .fold(0.0_f32, f32::max);
    for n in &graph.nodes {
        if !out.contains_key(&n.object_id) {
            out.insert(
                n.object_id,
                NodeRect {
                    x: extra_x,
                    y: max_y + V_GAP,
                    w: node_w,
                    h: node_h,
                },
            );
            extra_x += node_w + H_GAP;
        }
    }
    out
}

fn binary_children<'a>(id: u64, children: &BTreeMap<u64, Vec<&'a VizEdge>>) -> (Option<u64>, Option<u64>) {
    let mut left = None;
    let mut right = None;
    if let Some(edges) = children.get(&id) {
        for e in edges {
            if e.slot == "left" && left.is_none() {
                left = Some(e.to);
            } else if e.slot == "right" && right.is_none() {
                right = Some(e.to);
            } else if left.is_none() {
                left = Some(e.to);
            } else if right.is_none() {
                right = Some(e.to);
            }
        }
    }
    (left, right)
}

fn measure_binary(
    id: u64,
    children: &BTreeMap<u64, Vec<&VizEdge>>,
    node_w: f32,
    widths: &mut BTreeMap<u64, f32>,
    visiting: &mut BTreeSet<u64>,
) -> f32 {
    if !visiting.insert(id) {
        return node_w;
    }
    let (left, right) = binary_children(id, children);
    let lw = left
        .map(|c| measure_binary(c, children, node_w, widths, visiting))
        .unwrap_or(0.0);
    let rw = right
        .map(|c| measure_binary(c, children, node_w, widths, visiting))
        .unwrap_or(0.0);
    let total = match (left, right) {
        (None, None) => node_w,
        (Some(_), None) => (lw + node_w * 0.5 + H_GAP * 0.5).max(node_w),
        (None, Some(_)) => (rw + node_w * 0.5 + H_GAP * 0.5).max(node_w),
        (Some(_), Some(_)) => (lw + H_GAP + rw).max(node_w),
    };
    widths.insert(id, total);
    total
}

fn place_binary(
    id: u64,
    left_x: f32,
    y: f32,
    node_w: f32,
    node_h: f32,
    children: &BTreeMap<u64, Vec<&VizEdge>>,
    widths: &BTreeMap<u64, f32>,
    placed: &mut BTreeSet<u64>,
    out: &mut BTreeMap<u64, NodeRect>,
) {
    if !placed.insert(id) {
        return;
    }
    let total_w = widths.get(&id).copied().unwrap_or(node_w);
    let (left, right) = binary_children(id, children);
    let child_y = y + node_h + V_GAP;

    let node_x = match (left, right) {
        (None, None) => left_x + (total_w - node_w) * 0.5,
        (Some(l), None) => {
            let lw = widths.get(&l).copied().unwrap_or(node_w);
            place_binary(l, left_x, child_y, node_w, node_h, children, widths, placed, out);
            let l_cx = out.get(&l).map(|r| r.center_x()).unwrap_or(left_x + lw * 0.5);
            (l_cx + node_w * 0.35).min(left_x + total_w - node_w)
        }
        (None, Some(r)) => {
            let r_left = left_x + node_w * 0.5 + H_GAP * 0.5;
            place_binary(r, r_left, child_y, node_w, node_h, children, widths, placed, out);
            let r_cx = out.get(&r).map(|rect| rect.center_x()).unwrap_or(r_left + node_w * 0.5);
            (r_cx - node_w * 1.35).max(left_x)
        }
        (Some(l), Some(r)) => {
            let lw = widths.get(&l).copied().unwrap_or(node_w);
            place_binary(l, left_x, child_y, node_w, node_h, children, widths, placed, out);
            place_binary(r, left_x + lw + H_GAP, child_y, node_w, node_h, children, widths, placed, out);
            let l_cx = out.get(&l).map(|rect| rect.center_x()).unwrap_or(left_x + lw * 0.5);
            let r_cx = out
                .get(&r)
                .map(|rect| rect.center_x())
                .unwrap_or(left_x + lw + H_GAP + node_w * 0.5);
            (l_cx + r_cx) * 0.5 - node_w * 0.5
        }
    };

    out.insert(
        id,
        NodeRect {
            x: node_x,
            y,
            w: node_w,
            h: node_h,
        },
    );
}

fn measure_nary(
    id: u64,
    children: &BTreeMap<u64, Vec<&VizEdge>>,
    node_w: f32,
    widths: &mut BTreeMap<u64, f32>,
    visiting: &mut BTreeSet<u64>,
) -> f32 {
    if !visiting.insert(id) {
        return node_w;
    }
    let kids = children.get(&id).map(Vec::as_slice).unwrap_or(&[]);
    if kids.is_empty() {
        widths.insert(id, node_w);
        return node_w;
    }
    let mut sum = 0.0;
    for (i, e) in kids.iter().enumerate() {
        if i > 0 {
            sum += H_GAP;
        }
        sum += measure_nary(e.to, children, node_w, widths, visiting);
    }
    let total = sum.max(node_w);
    widths.insert(id, total);
    total
}

fn place_nary(
    id: u64,
    left_x: f32,
    y: f32,
    node_w: f32,
    node_h: f32,
    children: &BTreeMap<u64, Vec<&VizEdge>>,
    widths: &BTreeMap<u64, f32>,
    placed: &mut BTreeSet<u64>,
    out: &mut BTreeMap<u64, NodeRect>,
) {
    if !placed.insert(id) {
        return;
    }
    let total_w = widths.get(&id).copied().unwrap_or(node_w);
    out.insert(
        id,
        NodeRect {
            x: left_x + (total_w - node_w) * 0.5,
            y,
            w: node_w,
            h: node_h,
        },
    );
    let kids = children.get(&id).map(Vec::as_slice).unwrap_or(&[]);
    let mut cursor = left_x;
    for e in kids {
        let kw = widths.get(&e.to).copied().unwrap_or(node_w);
        place_nary(e.to, cursor, y + node_h + V_GAP, node_w, node_h, children, widths, placed, out);
        cursor += kw + H_GAP;
    }
}

fn layout_layered(graph: &VizGraph, node_w: f32, node_h: f32) -> BTreeMap<u64, NodeRect> {
    let mut adj: BTreeMap<u64, Vec<u64>> = BTreeMap::new();
    for e in &graph.edges {
        if !e.back_edge {
            adj.entry(e.from).or_default().push(e.to);
        }
    }
    let mut level: BTreeMap<u64, usize> = BTreeMap::new();
    let mut queue = VecDeque::new();
    if let Some(root) = graph.root_id.or_else(|| graph.nodes.first().map(|n| n.object_id)) {
        level.insert(root, 0);
        queue.push_back(root);
    }
    while let Some(u) = queue.pop_front() {
        let d = level[&u];
        if let Some(nexts) = adj.get(&u) {
            for &v in nexts {
                if !level.contains_key(&v) {
                    level.insert(v, d + 1);
                    queue.push_back(v);
                }
            }
        }
    }
    let max_d = level.values().copied().max().unwrap_or(0);
    for n in &graph.nodes {
        level.entry(n.object_id).or_insert(max_d + 1);
    }
    let mut layers: BTreeMap<usize, Vec<u64>> = BTreeMap::new();
    for n in &graph.nodes {
        layers.entry(level[&n.object_id]).or_default().push(n.object_id);
    }
    let mut out = BTreeMap::new();
    let step_x = node_w + H_GAP;
    let step_y = node_h + V_GAP;
    for (layer_idx, ids) in layers {
        let row_w = ids.len() as f32 * node_w + (ids.len().saturating_sub(1) as f32) * H_GAP;
        let start_x = -row_w * 0.5;
        for (i, id) in ids.into_iter().enumerate() {
            out.insert(
                id,
                NodeRect {
                    x: start_x + i as f32 * step_x,
                    y: layer_idx as f32 * step_y,
                    w: node_w,
                    h: node_h,
                },
            );
        }
    }
    out
}

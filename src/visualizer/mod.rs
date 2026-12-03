pub mod layout;
#[cfg(test)]
mod tests;
pub mod view;

use serde::Deserialize;
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    sync::Arc,
};

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct VizResponse {
    pub epoch: u64,
    pub kind: String,
    pub id: String,
    pub root_name: String,
    pub root_type: String,
    pub root_object_id: Option<u64>,
    pub detected_view: String,
    pub active_view: String,
    pub available_views: Vec<String>,
    pub frame_ints: Vec<FrameInt>,
    pub sequence: Option<VizSequence>,
    pub table: Option<VizTable>,
    pub buckets: Option<VizBuckets>,
    pub graph: Option<VizGraph>,
    pub error: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct FrameInt {
    pub name: String,
    pub value: i64,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct VizSequence {
    pub items: Vec<VizSeqItem>,
    pub total: usize,
    pub truncated: bool,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct VizSeqItem {
    pub index: usize,
    pub value: String,
    pub type_name: String,
    pub kind: String,
    pub object_id: Option<u64>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct VizTable {
    pub entries: Vec<VizTableEntry>,
    pub total: usize,
    pub truncated: bool,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct VizTableEntry {
    pub index: usize,
    pub key: String,
    pub value: String,
    pub key_type: String,
    pub value_type: String,
    pub key_id: Option<u64>,
    pub value_id: Option<u64>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct VizBuckets {
    pub capacity: usize,
    pub size: usize,
    pub non_empty: usize,
    pub max_chain: usize,
    pub treeified: usize,
    pub buckets: Vec<VizBucket>,
    pub truncated: bool,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct VizBucket {
    pub index: usize,
    pub treeified: bool,
    pub entries: Vec<VizBucketEntry>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct VizBucketEntry {
    pub key: String,
    pub value: String,
    pub hash: i32,
    pub object_id: u64,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct VizGraph {
    pub layout: String,
    pub root_id: Option<u64>,
    pub nodes: Vec<VizNode>,
    pub edges: Vec<VizEdge>,
    pub truncated: bool,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct VizNode {
    pub object_id: u64,
    pub label: String,
    pub sublabel: String,
    pub type_name: String,
    pub color: String,
    pub fields: Vec<VizField>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct VizField {
    pub name: String,
    pub value: String,
    pub type_name: String,
    pub kind: String,
    pub object_id: Option<u64>,
    pub expandable: bool,
    pub preview: Vec<VizField>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct VizEdge {
    pub from: u64,
    pub to: u64,
    pub label: String,
    pub slot: String,
    pub back_edge: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DiffKind {
    Unchanged,
    Added,
    Modified,
}

/// RAD-Debugger-inspired 2D canvas camera (view center in canvas space + zoom factor).
#[derive(Clone, Copy, Debug)]
pub struct Camera {
    pub center_x: f32,
    pub center_y: f32,
    pub zoom: f32,
    pub auto_fitted: bool,
}

impl Default for Camera {
    fn default() -> Self {
        Self {
            center_x: 0.0,
            center_y: 0.0,
            zoom: 1.0,
            auto_fitted: false,
        }
    }
}

impl Camera {
    pub fn screen_from_canvas(&self, viewport_w: f32, viewport_h: f32, cx: f32, cy: f32) -> (f32, f32) {
        (
            viewport_w * 0.5 + (cx - self.center_x) * self.zoom,
            viewport_h * 0.5 + (cy - self.center_y) * self.zoom,
        )
    }

    pub fn canvas_from_screen(&self, viewport_w: f32, viewport_h: f32, sx: f32, sy: f32) -> (f32, f32) {
        (
            (sx - viewport_w * 0.5) / self.zoom + self.center_x,
            (sy - viewport_h * 0.5) / self.zoom + self.center_y,
        )
    }

    pub fn zoom_by(&mut self, factor: f32) {
        self.zoom = (self.zoom * factor).clamp(0.25, 3.0);
        self.auto_fitted = true;
    }

    pub fn zoom_at(&mut self, viewport_w: f32, viewport_h: f32, sx: f32, sy: f32, factor: f32) {
        let (before_x, before_y) = self.canvas_from_screen(viewport_w, viewport_h, sx, sy);
        self.zoom = (self.zoom * factor).clamp(0.25, 3.0);
        let (after_x, after_y) = self.canvas_from_screen(viewport_w, viewport_h, sx, sy);
        self.center_x += before_x - after_x;
        self.center_y += before_y - after_y;
        self.auto_fitted = true;
    }

    pub fn pan_screen(&mut self, dx: f32, dy: f32) {
        self.center_x -= dx / self.zoom;
        self.center_y -= dy / self.zoom;
        self.auto_fitted = true;
    }

    pub fn fit_bounds(&mut self, viewport_w: f32, viewport_h: f32, bounds: layout::Bounds) {
        let bw = (bounds.max_x - bounds.min_x).max(1.0);
        let bh = (bounds.max_y - bounds.min_y).max(1.0);
        self.center_x = (bounds.min_x + bounds.max_x) * 0.5;
        self.center_y = (bounds.min_y + bounds.max_y) * 0.5;
        if viewport_w > 40.0 && viewport_h > 40.0 {
            let zx = (viewport_w - 48.0) / bw;
            let zy = (viewport_h - 48.0) / bh;
            self.zoom = zx.min(zy).clamp(0.35, 1.15);
        } else {
            self.zoom = 1.0;
        }
        self.auto_fitted = true;
    }
}

#[derive(Clone, Debug)]
pub struct PinnedTarget {
    pub id: String,
    pub label: String,
    pub mode: String,
    pub max_nodes: usize,
    pub pinned_indices: BTreeSet<String>,
    pub selected_node: Option<u64>,
    pub show_fields: bool,
    pub drawer_expanded: BTreeSet<String>,
    pub camera: Camera,
}

impl PinnedTarget {
    pub fn new(id: String, label: String) -> Self {
        Self {
            id,
            label,
            mode: "auto".into(),
            max_nodes: 128,
            pinned_indices: BTreeSet::new(),
            selected_node: None,
            show_fields: false,
            drawer_expanded: BTreeSet::new(),
            camera: Camera::default(),
        }
    }
}

#[derive(Default)]
pub struct State {
    pub targets: Vec<PinnedTarget>,
    pub active: usize,
    pub snapshots: BTreeMap<String, VizResponse>,
    pub previous: BTreeMap<String, VizResponse>,
    pub loading: BTreeSet<String>,
    pub epoch: u64,
    pub dragging_canvas: Option<(f32, f32)>,
    pub canvas_viewport: (f32, f32),
    pub canvas_origin: (f32, f32),
    layout_cache: BTreeMap<(String, bool), Arc<layout::GraphLayout>>,
    table_diffs: BTreeMap<String, HashMap<String, DiffKind>>,
    node_diffs: BTreeMap<String, HashMap<u64, DiffKind>>,
}

impl State {
    pub fn active_target(&self) -> Option<&PinnedTarget> {
        self.targets.get(self.active)
    }

    pub fn active_target_mut(&mut self) -> Option<&mut PinnedTarget> {
        self.targets.get_mut(self.active)
    }

    pub fn pin(&mut self, id: String, label: String) -> usize {
        if let Some(idx) = self.targets.iter().position(|t| t.id == id) {
            self.active = idx;
            return idx;
        }
        self.targets.push(PinnedTarget::new(id, label));
        self.active = self.targets.len() - 1;
        self.active
    }

    pub fn unpin(&mut self, index: usize) {
        if index < self.targets.len() {
            let removed = self.targets.remove(index);
            self.snapshots.remove(&removed.id);
            self.previous.remove(&removed.id);
            self.loading.remove(&removed.id);
            self.layout_cache.remove(&(removed.id.clone(), false));
            self.layout_cache.remove(&(removed.id.clone(), true));
            self.table_diffs.remove(&removed.id);
            self.node_diffs.remove(&removed.id);
            if self.active >= self.targets.len() && !self.targets.is_empty() {
                self.active = self.targets.len() - 1;
            }
        }
    }

    pub fn on_new_epoch(&mut self, epoch: u64) {
        if epoch != self.epoch {
            self.previous = self.snapshots.clone();
            self.epoch = epoch;
            self.loading.clear();
            self.table_diffs.clear();
            self.node_diffs.clear();
        }
    }

    pub fn invalidate(&mut self) {
        self.loading.clear();
    }

    pub fn cached_layout(&self, target_id: &str, show_fields: bool) -> Option<Arc<layout::GraphLayout>> {
        self.layout_cache
            .get(&(target_id.to_owned(), show_fields))
            .cloned()
    }

    pub fn apply(&mut self, response: VizResponse) {
        if response.epoch != self.epoch && self.epoch != 0 {
            return;
        }
        let id = response.id.clone();
        self.loading.remove(&id);
        self.layout_cache.remove(&(id.clone(), false));
        self.layout_cache.remove(&(id.clone(), true));
        if let Some(graph) = &response.graph {
            let compact = Arc::new(layout::compute_layout_sized(
                graph,
                layout::NODE_W,
                layout::NODE_H,
            ));
            let expanded = Arc::new(layout::compute_layout_sized(
                graph,
                layout::NODE_W_EXPANDED,
                layout::NODE_H_EXPANDED,
            ));
            if let Some(target) = self.targets.iter_mut().find(|t| t.id == id) {
                if !target.camera.auto_fitted {
                    let chosen = if target.show_fields { &expanded } else { &compact };
                    if !chosen.nodes.is_empty() {
                        target.camera.fit_bounds(
                            if self.canvas_viewport.0 > 40.0 {
                                self.canvas_viewport.0
                            } else {
                                520.0
                            },
                            if self.canvas_viewport.1 > 40.0 {
                                self.canvas_viewport.1
                            } else {
                                320.0
                            },
                            chosen.bounds,
                        );
                    }
                }
            }
            self.layout_cache.insert((id.clone(), false), compact);
            self.layout_cache.insert((id.clone(), true), expanded);
        }
        // Precompute O(1) diff maps against `previous`.
        if let Some(prev_table) = self.previous.get(&id).and_then(|r| r.table.as_ref()) {
            if let Some(cur_table) = &response.table {
                let prev_map: HashMap<&str, &str> = prev_table
                    .entries
                    .iter()
                    .map(|e| (e.key.as_str(), e.value.as_str()))
                    .collect();
                let mut diffs = HashMap::with_capacity(cur_table.entries.len());
                for e in &cur_table.entries {
                    let kind = match prev_map.get(e.key.as_str()) {
                        None => DiffKind::Added,
                        Some(&old) if old != e.value => DiffKind::Modified,
                        Some(_) => DiffKind::Unchanged,
                    };
                    diffs.insert(e.key.clone(), kind);
                }
                self.table_diffs.insert(id.clone(), diffs);
            }
        }
        if let Some(prev_graph) = self.previous.get(&id).and_then(|r| r.graph.as_ref()) {
            if let Some(cur_graph) = &response.graph {
                let prev_map: HashMap<u64, &str> = prev_graph
                    .nodes
                    .iter()
                    .map(|n| (n.object_id, n.label.as_str()))
                    .collect();
                let mut diffs = HashMap::with_capacity(cur_graph.nodes.len());
                for n in &cur_graph.nodes {
                    let kind = match prev_map.get(&n.object_id) {
                        None => DiffKind::Added,
                        Some(&old) if old != n.label => DiffKind::Modified,
                        Some(_) => DiffKind::Unchanged,
                    };
                    diffs.insert(n.object_id, kind);
                }
                self.node_diffs.insert(id.clone(), diffs);
            }
        }
        self.snapshots.insert(id, response);
    }

    pub fn seq_diff(&self, target_id: &str, index: usize, value: &str) -> DiffKind {
        let Some(prev) = self.previous.get(target_id).and_then(|r| r.sequence.as_ref()) else {
            return DiffKind::Unchanged;
        };
        match prev.items.get(index) {
            None => DiffKind::Added,
            Some(old) if old.value != value => DiffKind::Modified,
            Some(_) => DiffKind::Unchanged,
        }
    }

    pub fn table_diff(&self, target_id: &str, key: &str, value: &str) -> DiffKind {
        if let Some(map) = self.table_diffs.get(target_id) {
            return map.get(key).copied().unwrap_or(DiffKind::Unchanged);
        }
        let Some(prev) = self.previous.get(target_id).and_then(|r| r.table.as_ref()) else {
            return DiffKind::Unchanged;
        };
        match prev.entries.iter().find(|e| e.key == key) {
            None => DiffKind::Added,
            Some(old) if old.value != value => DiffKind::Modified,
            Some(_) => DiffKind::Unchanged,
        }
    }

    pub fn node_diff(&self, target_id: &str, object_id: u64, label: &str) -> DiffKind {
        if let Some(map) = self.node_diffs.get(target_id) {
            return map.get(&object_id).copied().unwrap_or(DiffKind::Unchanged);
        }
        let Some(prev) = self.previous.get(target_id).and_then(|r| r.graph.as_ref()) else {
            return DiffKind::Unchanged;
        };
        match prev.nodes.iter().find(|n| n.object_id == object_id) {
            None => DiffKind::Added,
            Some(old) if old.label != label => DiffKind::Modified,
            Some(_) => DiffKind::Unchanged,
        }
    }
}

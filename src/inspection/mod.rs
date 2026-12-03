mod smoke;
#[cfg(test)]
mod tests;
pub mod transport;
mod view;
use serde::Deserialize;
pub use smoke::run as run_smoke;
use std::collections::{BTreeMap, BTreeSet, HashMap};

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct Node {
    pub id: String,
    pub name: String,
    pub type_name: String,
    pub declared_type: String,
    pub summary: String,
    pub kind: String,
    pub expandable: bool,
    pub object_id: Option<u64>,
    pub count: Option<usize>,
    pub detail: String,
}
#[derive(Default, Deserialize)]
#[serde(default)]
pub struct Response {
    pub epoch: u64,
    pub kind: String,
    pub id: String,
    pub start: usize,
    pub locals: Vec<Node>,
    pub watches: Vec<Node>,
    pub nodes: Vec<Node>,
    pub total: usize,
    pub next: usize,
    pub error: Option<String>,
    pub locals_error: Option<String>,
}
#[derive(Clone, Debug, Default)]
pub struct Children {
    pub nodes: Vec<Node>,
    pub next: usize,
    pub total: usize,
    pub error: Option<String>,
}
struct PrevSummary {
    summary: String,
    object_id: Option<u64>,
    type_name: String,
}

#[derive(Default)]
pub struct State {
    pub epoch: u64,
    pub locals: Vec<Node>,
    pub watches: Vec<Node>,
    pub children: BTreeMap<String, Children>,
    pub expanded: BTreeSet<String>,
    pub pending: BTreeSet<String>,
    pub changed: BTreeSet<String>,
    pub error: Option<String>,
    pub locals_error: Option<String>,
    pub stale: bool,
    pub loading: bool,
    previous: HashMap<String, PrevSummary>,
    context: String,
}
impl State {
    pub fn invalidate(&mut self) {
        self.epoch += 1;
        self.stale = true;
        self.loading = false;
        self.pending.clear();
    }
    pub fn begin(&mut self, context: String) -> u64 {
        self.previous.clear();
        if self.context == context {
            let old_children = std::mem::take(&mut self.children);
            for n in self
                .locals
                .iter()
                .chain(&self.watches)
                .chain(old_children.values().flat_map(|v| &v.nodes))
            {
                self.previous.insert(
                    n.id.clone(),
                    PrevSummary {
                        summary: n.summary.clone(),
                        object_id: n.object_id,
                        type_name: n.type_name.clone(),
                    },
                );
            }
        } else {
            self.children.clear();
        }
        self.context = context;
        self.epoch += 1;
        self.pending.clear();
        self.changed.clear();
        self.error = None;
        self.locals_error = None;
        self.stale = true;
        self.loading = true;
        self.epoch
    }
    pub fn apply(&mut self, response: Response) -> Vec<String> {
        if response.epoch != self.epoch {
            return vec![];
        }
        let mut to_expand = Vec::new();
        if response.kind == "snapshot" {
            self.loading = false;
            self.stale = false;
            self.error = response.error;
            self.locals_error = response.locals_error;
            self.locals = response.locals;
            self.watches = response.watches;
            for node in self.locals.iter().chain(&self.watches) {
                if self.previous.get(&node.id).is_some_and(|old| {
                    old.summary != node.summary
                        || old.object_id != node.object_id
                        || old.type_name != node.type_name
                }) {
                    self.changed.insert(node.id.clone());
                }
                if node.expandable
                    && self.expanded.contains(&node.id)
                    && !self.children.contains_key(&node.id)
                    && !self.pending.contains(&node.id)
                {
                    to_expand.push(node.id.clone());
                }
            }
        } else {
            self.pending.remove(&response.id);
            for node in &response.nodes {
                if self.previous.get(&node.id).is_some_and(|old| {
                    old.summary != node.summary
                        || old.object_id != node.object_id
                        || old.type_name != node.type_name
                }) {
                    self.changed.insert(node.id.clone());
                }
                if node.expandable
                    && self.expanded.contains(&node.id)
                    && !self.children.contains_key(&node.id)
                    && !self.pending.contains(&node.id)
                {
                    to_expand.push(node.id.clone());
                }
            }
            let children = self.children.entry(response.id).or_default();
            if response.start == 0 {
                children.nodes.clear();
            }
            children.nodes.extend(response.nodes);
            children.total = response.total;
            children.next = response.next;
            children.error = response.error;
        }
        to_expand
    }
    pub fn previous_value(&self, id: &str) -> Option<&str> {
        self.previous.get(id).map(|node| node.summary.as_str())
    }
}

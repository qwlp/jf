use serde::{Deserialize, Serialize};
use std::{collections::BTreeSet, path::Path};
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Tab {
    Source,
    Disassembly,
    NativeAssembly,
    Visualizer,
    Targets,
    Watch,
    Locals,
    Output,
    Breakpoints,
    CallStack,
    Threads,
}
impl Tab {
    pub const ALL: [Self; 11] = [
        Self::Source,
        Self::Disassembly,
        Self::NativeAssembly,
        Self::Visualizer,
        Self::Targets,
        Self::Watch,
        Self::Locals,
        Self::Output,
        Self::Breakpoints,
        Self::CallStack,
        Self::Threads,
    ];
    pub fn label(self) -> &'static str {
        match self {
            Self::Source => "Source",
            Self::Disassembly => "Disassembly",
            Self::NativeAssembly => "Native Assembly",
            Self::Visualizer => "Visualizer",
            Self::Targets => "Targets",
            Self::Watch => "Watch",
            Self::Locals => "Locals",
            Self::Output => "Output",
            Self::Breakpoints => "Breakpoints",
            Self::CallStack => "Call Stack",
            Self::Threads => "Threads",
        }
    }
    pub fn from_label(s: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|t| t.label() == s || (*t == Self::Disassembly && s == "Bytecode"))
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum Axis {
    Horizontal,
    Vertical,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Edge {
    Center,
    Left,
    Right,
    Top,
    Bottom,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Node {
    Pane {
        id: u64,
        tabs: Vec<Tab>,
        active: Tab,
    },
    Split {
        id: u64,
        axis: Axis,
        ratio: f32,
        first: Box<Node>,
        second: Box<Node>,
    },
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Layout {
    pub version: u32,
    pub root: Node,
    next_id: u64,
}
impl Default for Layout {
    fn default() -> Self {
        use Tab::*;
        let pane = |id, tabs: Vec<Tab>| Node::Pane {
            id,
            active: tabs[0],
            tabs,
        };
        let split = |id, axis, ratio, first, second| Node::Split {
            id,
            axis,
            ratio,
            first: Box::new(first),
            second: Box::new(second),
        };
        Self {
            version: 1,
            next_id: 10,
            root: split(
                1,
                Axis::Horizontal,
                0.70,
                split(
                    2,
                    Axis::Vertical,
                    0.64,
                    pane(3, vec![Source]),
                    pane(4, vec![Disassembly, NativeAssembly, Visualizer]),
                ),
                split(
                    5,
                    Axis::Vertical,
                    0.25,
                    pane(6, vec![Targets]),
                    split(
                        7,
                        Axis::Vertical,
                        0.67,
                        pane(8, vec![Watch, Locals, Output, Breakpoints]),
                        pane(9, vec![CallStack, Threads]),
                    ),
                ),
            ),
        }
    }
}
impl Node {
    pub fn id(&self) -> u64 {
        match self {
            Self::Pane { id, .. } | Self::Split { id, .. } => *id,
        }
    }
    fn pane_mut(&mut self, target: u64) -> Option<&mut Node> {
        if self.id() == target {
            return Some(self);
        }
        match self {
            Self::Split { first, second, .. } => {
                first.pane_mut(target).or_else(|| second.pane_mut(target))
            }
            _ => None,
        }
    }
    pub(super) fn pane_for(&self, tab: Tab) -> Option<u64> {
        match self {
            Self::Pane { id, tabs, .. } => tabs.contains(&tab).then_some(*id),
            Self::Split { first, second, .. } => {
                first.pane_for(tab).or_else(|| second.pane_for(tab))
            }
        }
    }
    pub(super) fn is_visible(&self, tab: Tab) -> bool {
        match self {
            Self::Pane { active, .. } => *active == tab,
            Self::Split { first, second, .. } => first.is_visible(tab) || second.is_visible(tab),
        }
    }
    fn remove(self, tab: Tab) -> Option<Self> {
        match self {
            Self::Pane {
                id,
                mut tabs,
                active,
            } => {
                tabs.retain(|t| *t != tab);
                if tabs.is_empty() {
                    None
                } else {
                    let active = if tabs.contains(&active) {
                        active
                    } else {
                        tabs[0]
                    };
                    Some(Self::Pane { id, tabs, active })
                }
            }
            Self::Split {
                id,
                axis,
                ratio,
                first,
                second,
            } => match (first.remove(tab), second.remove(tab)) {
                (Some(first), Some(second)) => Some(Self::Split {
                    id,
                    axis,
                    ratio,
                    first: Box::new(first),
                    second: Box::new(second),
                }),
                (Some(node), None) | (None, Some(node)) => Some(node),
                _ => None,
            },
        }
    }
}
impl Layout {
    pub fn activate(&mut self, tab: Tab) {
        if let Some(id) = self.root.pane_for(tab) {
            if let Some(Node::Pane { active, .. }) = self.root.pane_mut(id) {
                *active = tab;
            }
        }
    }
    pub fn active_tabs(&self) -> Vec<Tab> {
        fn collect(n: &Node, v: &mut Vec<Tab>) {
            match n {
                Node::Pane { active, .. } => v.push(*active),
                Node::Split { first, second, .. } => {
                    collect(first, v);
                    collect(second, v);
                }
            }
        }
        let mut result = vec![];
        collect(&self.root, &mut result);
        result
    }
    pub fn move_tab(&mut self, tab: Tab, target: u64, edge: Edge, before: Option<Tab>) -> bool {
        let Some(source) = self.root.pane_for(tab) else {
            return false;
        };
        let mut next = self.clone();
        if source == target {
            if let Some(Node::Pane { tabs, .. }) = next.root.pane_mut(target) {
                if edge != Edge::Center && tabs.len() == 1 {
                    return false;
                }
            }
        }
        if source == target && edge == Edge::Center && before == Some(tab) {
            return false;
        }
        if source == target && edge == Edge::Center {
            if let Some(Node::Pane { tabs, active, .. }) = next.root.pane_mut(target) {
                tabs.retain(|t| *t != tab);
                let i = before
                    .and_then(|b| tabs.iter().position(|t| *t == b))
                    .unwrap_or(tabs.len());
                tabs.insert(i, tab);
                *active = tab;
            }
        } else {
            let Some(root) = next.root.clone().remove(tab) else {
                return false;
            };
            next.root = root;
            let leaf_id = next.next_id;
            let split_id = leaf_id + 1;
            next.next_id += 2;
            let Some(destination) = next.root.pane_mut(target) else {
                return false;
            };
            if edge == Edge::Center {
                if let Node::Pane { tabs, active, .. } = destination {
                    let i = before
                        .and_then(|b| tabs.iter().position(|t| *t == b))
                        .unwrap_or(tabs.len());
                    tabs.insert(i, tab);
                    *active = tab;
                } else {
                    return false;
                }
            } else {
                let old = destination.clone();
                let new = Node::Pane {
                    id: leaf_id,
                    tabs: vec![tab],
                    active: tab,
                };
                let (first, second) = if matches!(edge, Edge::Left | Edge::Top) {
                    (new, old)
                } else {
                    (old, new)
                };
                *destination = Node::Split {
                    id: split_id,
                    axis: if matches!(edge, Edge::Left | Edge::Right) {
                        Axis::Horizontal
                    } else {
                        Axis::Vertical
                    },
                    ratio: 0.5,
                    first: Box::new(first),
                    second: Box::new(second),
                };
            }
        }
        if next.validate() {
            *self = next;
            true
        } else {
            false
        }
    }
    pub fn resize(&mut self, id: u64, ratio: f32) {
        if !ratio.is_finite() {
            return;
        }
        if let Some(Node::Split { ratio: value, .. }) = self.root.pane_mut(id) {
            *value = ratio.clamp(0.10, 0.90);
        }
    }
    pub fn validate(&self) -> bool {
        fn walk(n: &Node, tabs: &mut BTreeSet<Tab>, ids: &mut BTreeSet<u64>) -> bool {
            if !ids.insert(n.id()) {
                return false;
            }
            match n {
                Node::Pane {
                    tabs: items,
                    active,
                    ..
                } => {
                    !items.is_empty()
                        && items.contains(active)
                        && items.iter().all(|t| tabs.insert(*t))
                }
                Node::Split {
                    ratio,
                    first,
                    second,
                    ..
                } => {
                    ratio.is_finite()
                        && (0.1..=0.9).contains(ratio)
                        && walk(first, tabs, ids)
                        && walk(second, tabs, ids)
                }
            }
        }
        let mut tabs = BTreeSet::new();
        let mut ids = BTreeSet::new();
        self.version == 1
            && walk(&self.root, &mut tabs, &mut ids)
            && tabs.len() == Tab::ALL.len()
            && ids.iter().all(|id| *id < self.next_id)
    }
    pub fn load(path: &Path) -> Result<Self, String> {
        match std::fs::read(path) {
            Ok(bytes) => {
                let mut layout: Self = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
                // Older layouts predate the native or visualizer panes. Preserve their split/tab arrangement.
                if layout.root.pane_for(Tab::NativeAssembly).is_none() {
                    if let Some(id) = layout.root.pane_for(Tab::Disassembly) {
                        if let Some(Node::Pane { tabs, .. }) = layout.root.pane_mut(id) {
                            tabs.push(Tab::NativeAssembly);
                        }
                    }
                }
                if layout.root.pane_for(Tab::Visualizer).is_none() {
                    if let Some(id) = layout.root.pane_for(Tab::Disassembly) {
                        if let Some(Node::Pane { tabs, .. }) = layout.root.pane_mut(id) {
                            tabs.push(Tab::Visualizer);
                        }
                    }
                }
                if layout.validate() {
                    Ok(layout)
                } else {
                    Err("Invalid saved pane layout".into())
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(e.to_string()),
        }
    }
    pub fn save(&self, path: &Path) -> Result<(), String> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        let temp = path.with_extension(format!("{}.tmp", std::process::id()));
        let data = serde_json::to_vec_pretty(self).map_err(|e| e.to_string())?;
        std::fs::write(&temp, data)
            .and_then(|_| std::fs::rename(&temp, path))
            .map_err(|e| e.to_string())
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn docking_preserves_all_tabs_and_collapses_empty_panes() {
        let mut l = Layout::default();
        assert!(l.move_tab(Tab::Disassembly, 3, Edge::Center, None));
        assert!(l.validate());
        assert!(l.move_tab(Tab::Disassembly, 3, Edge::Right, None));
        assert!(l.validate());
        assert!(l.move_tab(Tab::Watch, 8, Edge::Center, Some(Tab::Locals)));
        assert!(l.validate());
        let saved = l.clone();
        assert!(!l.move_tab(Tab::Source, 999, Edge::Top, None));
        assert_eq!(l, saved);
    }
    #[test]
    fn old_layout_adds_native_tab_without_rearranging_panes() {
        let mut layout = Layout::default();
        layout.resize(1, 0.55);
        if let Some(Node::Pane { tabs, .. }) = layout.root.pane_mut(4) {
            tabs.retain(|t| *t != Tab::NativeAssembly);
        }
        let path = std::env::temp_dir().join(format!("jf-old-layout-{}.json", std::process::id()));
        std::fs::write(&path, serde_json::to_vec(&layout).unwrap()).unwrap();
        let loaded = Layout::load(&path).unwrap();
        assert!(loaded.validate());
        assert_eq!(loaded.root.pane_for(Tab::NativeAssembly), Some(4));
        if let Some(Node::Pane { tabs, .. }) = layout.root.pane_mut(4) {
            tabs.push(Tab::NativeAssembly);
        }
        assert_eq!(loaded, layout);
        std::fs::remove_file(path).unwrap();
    }
    #[test]
    fn round_trip_saves_layout() {
        let mut l = Layout::default();
        l.move_tab(Tab::Disassembly, 8, Edge::Bottom, None);
        l.resize(1, 0.55);
        l.activate(Tab::Locals);
        let p = std::env::temp_dir().join(format!("jf-layout-{}.json", std::process::id()));
        l.save(&p).unwrap();
        assert_eq!(l, Layout::load(&p).unwrap());
        std::fs::remove_file(p).unwrap();
    }
}

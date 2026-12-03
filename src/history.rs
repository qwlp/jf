use crate::{backend, disasm::Location, inspection, visualizer};
use std::collections::{BTreeMap, BTreeSet, VecDeque};

const MAX_HISTORY: usize = 256;

#[derive(Clone, Debug, Default)]
pub struct StopSnapshot {
    pub location: Option<Location>,
    pub source_class: String,
    pub current_line: Option<usize>,
    pub java_thread: String,
    pub selected_frame: usize,
    pub java_stack: Vec<backend::Frame>,
    pub locals: Vec<inspection::Node>,
    pub watches: Vec<inspection::Node>,
    pub children: BTreeMap<String, inspection::Children>,
    pub changed: BTreeSet<String>,
    pub viz_snapshots: BTreeMap<String, visualizer::VizResponse>,
}

#[derive(Default)]
pub struct History {
    pub entries: VecDeque<StopSnapshot>,
    /// `None` means viewing the live head (`entries.back()`).
    /// `Some(idx)` means time-traveling at `entries[idx]`.
    pub cursor: Option<usize>,
}

impl History {
    pub fn clear(&mut self) {
        self.entries.clear();
        self.cursor = None;
    }

    pub fn is_replaying(&self) -> bool {
        self.cursor.is_some()
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// 1-based display index of the current stop.
    pub fn position(&self) -> Option<(usize, usize)> {
        if self.entries.is_empty() {
            return None;
        }
        let idx = self.cursor.unwrap_or(self.entries.len() - 1);
        Some((idx + 1, self.entries.len()))
    }

    pub fn can_step_back(&self) -> bool {
        if self.entries.len() < 2 {
            return false;
        }
        match self.cursor {
            None => true,
            Some(idx) => idx > 0,
        }
    }

    pub fn push(&mut self, snapshot: StopSnapshot) {
        self.cursor = None;
        self.entries.push_back(snapshot);
        if self.entries.len() > MAX_HISTORY {
            self.entries.pop_front();
        }
    }

    pub fn latest_mut(&mut self) -> Option<&mut StopSnapshot> {
        self.entries.back_mut()
    }

    pub fn step_back(&mut self) -> Option<usize> {
        if self.entries.len() < 2 {
            return None;
        }
        let target = match self.cursor {
            None => self.entries.len() - 2,
            Some(0) => return None,
            Some(idx) => idx - 1,
        };
        self.cursor = Some(target);
        Some(target)
    }

    /// Steps forward in history. Returns `Some(None)` if we reached the live head,
    /// `Some(Some(idx))` if still in history, or `None` if already at live head.
    pub fn step_forward(&mut self) -> Option<Option<usize>> {
        let idx = self.cursor?;
        let next = idx + 1;
        if next + 1 >= self.entries.len() {
            self.cursor = None;
            Some(None)
        } else {
            self.cursor = Some(next);
            Some(Some(next))
        }
    }

    pub fn jump_to_live(&mut self) -> bool {
        if self.cursor.is_some() {
            self.cursor = None;
            true
        } else {
            false
        }
    }

    pub fn jump_to(&mut self, idx: usize) -> Option<usize> {
        if idx >= self.entries.len() {
            return None;
        }
        if idx + 1 >= self.entries.len() {
            self.cursor = None;
        } else {
            self.cursor = Some(idx);
        }
        Some(idx)
    }

    /// Find the most recent recorded stop strictly before the current cursor matching `(class, line)`.
    pub fn find_backward(&self, class: &str, line: usize) -> Option<usize> {
        if self.entries.is_empty() {
            return None;
        }
        let current = self.cursor.unwrap_or(self.entries.len() - 1);
        (0..current).rev().find(|&i| {
            let s = &self.entries[i];
            s.current_line == Some(line) && matches_class(s, class)
        })
    }

    /// Find the nearest recorded stop strictly after the current cursor matching `(class, line)`.
    pub fn find_forward(&self, class: &str, line: usize) -> Option<usize> {
        let current = self.cursor?;
        ((current + 1)..self.entries.len()).find(|&i| {
            let s = &self.entries[i];
            s.current_line == Some(line) && matches_class(s, class)
        })
    }

    pub fn get(&self, idx: usize) -> Option<&StopSnapshot> {
        self.entries.get(idx)
    }
}

fn matches_class(s: &StopSnapshot, class: &str) -> bool {
    s.source_class == class
        || s.location
            .as_ref()
            .is_some_and(|loc| loc.class == class)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stop(class: &str, line: usize) -> StopSnapshot {
        StopSnapshot {
            source_class: class.into(),
            current_line: Some(line),
            ..Default::default()
        }
    }

    #[test]
    fn step_back_forward_and_find_in_history() {
        let mut h = History::default();
        assert!(!h.can_step_back());
        h.push(stop("Demo", 10));
        h.push(stop("Demo", 15));
        h.push(stop("Demo", 20));
        assert!(h.can_step_back());
        assert_eq!(h.position(), Some((3, 3)));

        assert_eq!(h.find_backward("Demo", 15), Some(1));
        assert_eq!(h.find_backward("Demo", 10), Some(0));
        assert_eq!(h.find_backward("Demo", 99), None);

        assert_eq!(h.step_back(), Some(1));
        assert!(h.is_replaying());
        assert_eq!(h.position(), Some((2, 3)));
        assert_eq!(h.find_forward("Demo", 20), Some(2));

        assert_eq!(h.step_back(), Some(0));
        assert!(!h.can_step_back());
        assert_eq!(h.step_back(), None);

        assert_eq!(h.step_forward(), Some(Some(1)));
        assert_eq!(h.step_forward(), Some(None));
        assert!(!h.is_replaying());
        assert_eq!(h.position(), Some((3, 3)));
    }
}

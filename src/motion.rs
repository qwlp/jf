use super::*;
use std::time::Instant;

/// A retargetable transition: repeated steps continue from the displayed position.
pub struct Tween {
    pub value: f32,
    from: f32,
    pub target: f32,
    start: Instant,
    duration: f32,
}
impl Tween {
    pub fn new(value: f32) -> Self {
        Self {
            value,
            from: value,
            target: value,
            start: Instant::now(),
            duration: 0.14,
        }
    }
    pub fn retarget(&mut self, target: f32, now: Instant) {
        self.advance(now);
        self.from = self.value;
        self.target = target;
        self.start = now;
    }
    pub fn advance(&mut self, now: Instant) -> bool {
        let t = (now.duration_since(self.start).as_secs_f32() / self.duration).min(1.);
        let old = self.value;
        if t >= 1. {
            self.value = self.target;
            (old - self.value).abs() > 0.001
        } else {
            let eased = 1. - (1. - t).powi(4);
            self.value = self.from + (self.target - self.from) * eased;
            (old - self.value).abs() > 0.001 || (self.target - self.from).abs() > 0.001
        }
    }
}
impl Debugger {
    pub fn follow_execution(&mut self, line: usize) {
        let now = Instant::now();
        if let Some(marker) = &mut self.execution_motion {
            if marker.target != line as f32 {
                self.line_trail = Some((marker.target as usize, now));
            }
            // Large jumps fade into place rather than crossing unrelated source lines.
            if (marker.value - line as f32).abs() > 12. {
                *marker = Tween::new(line as f32);
            } else {
                marker.retarget(line as f32, now);
            }
        } else {
            self.execution_motion = Some(Tween::new(line as f32));
        }
        let handle = self.editor_scroll.0.borrow().base_handle.clone();
        let height = f32::from(handle.bounds().size.height);
        if height < 50. || self.tab != "Source" {
            return;
        }
        let offset = f32::from(handle.offset().y);
        let target = follow_offset(
            line,
            self.source_lines.len(),
            height,
            offset,
            self.code_row_height(),
        );
        if (target - offset).abs() > 0.5 {
            let mut motion = Tween::new(offset);
            motion.retarget(target, now);
            self.scroll_motion = Some(motion);
        }
    }
    pub fn has_active_motion(&self) -> bool {
        self.bytecode_scroll_motion.is_some()
            || self.scroll_motion.is_some()
            || self.native_scroll_motion.is_some()
            || self.line_trail.is_some()
            || self
                .execution_motion
                .as_ref()
                .is_some_and(|t| (t.value - t.target).abs() > 0.001)
            || self
                .bytecode_motion
                .as_ref()
                .is_some_and(|t| (t.value - t.target).abs() > 0.001)
            || self
                .native_motion
                .as_ref()
                .is_some_and(|t| (t.value - t.target).abs() > 0.001)
    }
    pub fn follow_native(&mut self, row: usize, center: bool) {
        let now = Instant::now();
        if let Some(marker) = &mut self.native_motion {
            if (marker.value - row as f32).abs() > 14. {
                *marker = Tween::new(row as f32);
            } else {
                marker.retarget(row as f32, now);
            }
        } else {
            self.native_motion = Some(Tween::new(row as f32));
        }
        let row_height = self.code_row_height();
        let handle = self.native.scroll.0.borrow().base_handle.clone();
        let height = f32::from(handle.bounds().size.height);
        if center || height < row_height * 2. {
            self.native_scroll_motion = None;
            self.native.scroll.scroll_to_item(
                row,
                if center {
                    ScrollStrategy::Center
                } else {
                    ScrollStrategy::Top
                },
            );
            return;
        }
        let offset = f32::from(handle.offset().y);
        let target = follow_offset(row + 1, self.native.code.len(), height, offset, row_height);
        if (target - offset).abs() > 0.5 {
            let mut motion = Tween::new(offset);
            motion.retarget(target, now);
            self.native_scroll_motion = Some(motion);
        }
    }
    pub fn advance_motion(&mut self) -> bool {
        let now = Instant::now();
        let mut changed = false;
        if let Some(t) = &mut self.bytecode_motion {
            changed |= t.advance(now);
        }
        if let Some(t) = &mut self.execution_motion {
            changed |= t.advance(now);
        }
        if let Some(t) = &mut self.native_motion {
            changed |= t.advance(now);
        }
        if let Some(t) = &mut self.bytecode_scroll_motion {
            changed |= t.advance(now);
            let handle = self.bytecode_scroll.0.borrow().base_handle.clone();
            let mut offset = handle.offset();
            if (t.value - t.target).abs() < 0.1 {
                offset.y = px(t.target);
                handle.set_offset(offset);
                self.bytecode_scroll_motion = None;
            } else {
                offset.y = px(t.value);
                handle.set_offset(offset);
            }
        }
        if let Some(t) = &mut self.scroll_motion {
            changed |= t.advance(now);
            let handle = self.editor_scroll.0.borrow().base_handle.clone();
            let mut offset = handle.offset();
            if (t.value - t.target).abs() < 0.1 {
                offset.y = px(t.target);
                handle.set_offset(offset);
                self.scroll_motion = None;
            } else {
                offset.y = px(t.value);
                handle.set_offset(offset);
            }
        }
        if let Some(t) = &mut self.native_scroll_motion {
            changed |= t.advance(now);
            let handle = self.native.scroll.0.borrow().base_handle.clone();
            let mut offset = handle.offset();
            if (t.value - t.target).abs() < 0.1 {
                offset.y = px(t.target);
                handle.set_offset(offset);
                self.native_scroll_motion = None;
            } else {
                offset.y = px(t.value);
                handle.set_offset(offset);
            }
        }
        if let Some((_, start)) = self.line_trail {
            changed = true;
            if now.duration_since(start) > Duration::from_millis(180) {
                self.line_trail = None;
            }
        }
        if !self.value_changes.is_empty() {
            self.value_changes
                .retain(|_, start| now.duration_since(*start) < Duration::from_millis(650));
        }
        changed
    }
    pub fn reset_motion(&mut self) {
        self.bytecode_motion = None;
        self.bytecode_scroll_motion = None;
        self.execution_motion = None;
        self.scroll_motion = None;
        self.native_motion = None;
        self.native_scroll_motion = None;
        self.line_trail = None;
        self.value_changes.clear();
    }
}
pub(super) fn follow_offset(
    line: usize,
    count: usize,
    height: f32,
    offset: f32,
    row_height: f32,
) -> f32 {
    let y = line.saturating_sub(1) as f32 * row_height;
    let margin = height.min(200.) * 0.22;
    let top = -offset;
    let target = if y < top + margin {
        -(y - margin)
    } else if y + row_height > top + height - margin {
        -(y - height + margin + row_height)
    } else {
        offset
    };
    target.clamp(-(count as f32 * row_height - height).max(0.), 0.)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[::core::prelude::v1::test]
    fn retarget_preserves_position() {
        let now = Instant::now();
        let mut t = Tween::new(2.);
        t.retarget(6., now);
        t.advance(now + Duration::from_millis(50));
        let mid = t.value;
        assert!(mid > 2. && mid < 6.);
        t.retarget(3., now + Duration::from_millis(50));
        assert!((mid - t.value).abs() < 0.001);
        t.advance(now + Duration::from_secs(1));
        assert_eq!(t.value, 3.);
    }
    #[::core::prelude::v1::test]
    fn camera_preserves_visible_lines_and_clamps() {
        assert_eq!(follow_offset(5, 100, 500., 0., 25.), 0.);
        assert!(follow_offset(40, 100, 500., 0., 25.) < 0.);
        assert_eq!(follow_offset(1, 100, 500., -500., 25.), 0.);
        assert_eq!(follow_offset(200, 200, 500., 0., 25.), -4500.);
    }
}

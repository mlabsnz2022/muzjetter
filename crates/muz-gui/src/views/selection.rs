use std::collections::BTreeSet;

/// Shared multi-row selection + checkbox state for tables and cleanup queues.
///
/// Keeps row highlights (`highlighted_ids`) distinct from checkbox ticks (`checked_ids`):
/// - Shift/Ctrl+click rows to highlight a contiguous or custom set of rows.
/// - Click any checkbox inside a multi-row highlight to tick or untick all highlighted rows
///   while preserving the row highlight afterward (`Esc` or plain clicking clears it).
/// - Or Shift+click directly between two checkboxes to toggle the full range.
#[derive(Default)]
pub struct MultiSelectState {
    pub checked_ids: BTreeSet<i64>,
    pub highlighted_ids: BTreeSet<i64>,
    pub anchor_id: Option<i64>,
    pub cursor_id: Option<i64>,
}

impl MultiSelectState {
    /// Prunes checked, highlighted, anchor, and cursor IDs so hidden rows are never acted on.
    pub fn retain_visible(&mut self, visible_ids: &[i64]) {
        let visible: BTreeSet<i64> = visible_ids.iter().copied().collect();
        self.checked_ids.retain(|id| visible.contains(id));
        self.highlighted_ids.retain(|id| visible.contains(id));
        if let Some(anchor) = self.anchor_id {
            if !visible.contains(&anchor) {
                self.anchor_id = None;
            }
        }
        if let Some(cursor) = self.cursor_id {
            if !visible.contains(&cursor) {
                self.cursor_id = None;
            }
        }
    }

    pub fn is_checked(&self, id: i64) -> bool {
        self.checked_ids.contains(&id)
    }

    pub fn is_highlighted(&self, id: i64) -> bool {
        self.highlighted_ids.contains(&id)
    }

    pub fn select_all_checked(&mut self, visible_ids: &[i64]) {
        for &id in visible_ids {
            self.checked_ids.insert(id);
        }
    }

    pub fn clear_checked(&mut self) {
        self.checked_ids.clear();
    }

    pub fn clear_highlight(&mut self) {
        self.highlighted_ids.clear();
        self.anchor_id = None;
        self.cursor_id = None;
    }

    pub fn focused_id(&self) -> Option<i64> {
        self.cursor_id
            .or(self.anchor_id)
            .or_else(|| self.highlighted_ids.iter().next().copied())
    }

    /// Steps focus up or down in `visible_ids` (used for arrow keys / W / S navigation),
    /// returning `(new_index, new_id)` if `visible_ids` is non-empty.
    pub fn step_focus(
        &mut self,
        visible_ids: &[i64],
        delta: isize,
        extend_shift: bool,
    ) -> Option<(usize, i64)> {
        if visible_ids.is_empty() {
            return None;
        }
        let cur_idx = self
            .focused_id()
            .and_then(|fid| visible_ids.iter().position(|&id| id == fid));
        let next_idx = match cur_idx {
            Some(i) => (i as isize + delta).clamp(0, visible_ids.len() as isize - 1) as usize,
            None => {
                if delta >= 0 {
                    0
                } else {
                    visible_ids.len() - 1
                }
            }
        };
        let next_id = visible_ids[next_idx];
        self.apply_focus_move(visible_ids, next_idx, next_id, extend_shift);
        Some((next_idx, next_id))
    }

    /// Jumps focus to start (`to_end = false`) or end (`to_end = true`) of `visible_ids`.
    pub fn jump_focus(
        &mut self,
        visible_ids: &[i64],
        to_end: bool,
        extend_shift: bool,
    ) -> Option<(usize, i64)> {
        if visible_ids.is_empty() {
            return None;
        }
        let next_idx = if to_end { visible_ids.len() - 1 } else { 0 };
        let next_id = visible_ids[next_idx];
        self.apply_focus_move(visible_ids, next_idx, next_id, extend_shift);
        Some((next_idx, next_id))
    }

    fn apply_focus_move(
        &mut self,
        visible_ids: &[i64],
        target_idx: usize,
        target_id: i64,
        extend_shift: bool,
    ) {
        if extend_shift {
            let anchor_idx = self
                .anchor_id
                .and_then(|aid| visible_ids.iter().position(|&id| id == aid))
                .unwrap_or(target_idx);
            let (lo, hi) = if anchor_idx <= target_idx {
                (anchor_idx, target_idx)
            } else {
                (target_idx, anchor_idx)
            };
            self.highlighted_ids.clear();
            for &id in &visible_ids[lo..=hi] {
                self.highlighted_ids.insert(id);
            }
            if self.anchor_id.is_none() {
                self.anchor_id = Some(target_id);
            }
            self.cursor_id = Some(target_id);
        } else {
            self.highlighted_ids.clear();
            self.highlighted_ids.insert(target_id);
            self.anchor_id = Some(target_id);
            self.cursor_id = Some(target_id);
        }
    }

    /// Handles plain, Ctrl, Shift, or Ctrl+Shift clicks on a visible row.
    pub fn handle_row_click(
        &mut self,
        visible_ids: &[i64],
        clicked_id: i64,
        shift: bool,
        ctrl: bool,
    ) {
        let Some(clicked_idx) = visible_ids.iter().position(|&id| id == clicked_id) else {
            return;
        };

        if shift {
            let anchor_idx = self
                .anchor_id
                .and_then(|aid| visible_ids.iter().position(|&id| id == aid))
                .unwrap_or(clicked_idx);
            let (lo, hi) = if anchor_idx <= clicked_idx {
                (anchor_idx, clicked_idx)
            } else {
                (clicked_idx, anchor_idx)
            };
            if !ctrl {
                self.highlighted_ids.clear();
            }
            for &id in &visible_ids[lo..=hi] {
                self.highlighted_ids.insert(id);
            }
            if self.anchor_id.is_none() {
                self.anchor_id = Some(clicked_id);
            }
            self.cursor_id = Some(clicked_id);
        } else if ctrl {
            if !self.highlighted_ids.remove(&clicked_id) {
                self.highlighted_ids.insert(clicked_id);
            }
            self.anchor_id = Some(clicked_id);
            self.cursor_id = Some(clicked_id);
        } else {
            self.highlighted_ids.clear();
            self.highlighted_ids.insert(clicked_id);
            self.anchor_id = Some(clicked_id);
            self.cursor_id = Some(clicked_id);
        }
    }

    /// Handles clicking a row's checkbox:
    /// - With Shift: applies `new_checked` across the anchor..=clicked range.
    /// - When clicking inside a multi-row highlight: applies `new_checked` to all highlighted
    ///   rows while keeping `highlighted_ids` intact afterward.
    /// - Otherwise: toggles just `clicked_id` and updates `anchor_id`.
    pub fn handle_checkbox_toggle(
        &mut self,
        visible_ids: &[i64],
        clicked_id: i64,
        new_checked: bool,
        shift: bool,
    ) {
        if shift {
            if let Some(clicked_idx) = visible_ids.iter().position(|&id| id == clicked_id) {
                let anchor_idx = self
                    .anchor_id
                    .and_then(|aid| visible_ids.iter().position(|&id| id == aid))
                    .unwrap_or(clicked_idx);
                let (lo, hi) = if anchor_idx <= clicked_idx {
                    (anchor_idx, clicked_idx)
                } else {
                    (clicked_idx, anchor_idx)
                };
                for &id in &visible_ids[lo..=hi] {
                    set_checked_id(&mut self.checked_ids, id, new_checked);
                }
                self.anchor_id = Some(clicked_id);
                return;
            }
        }

        if self.highlighted_ids.len() > 1 && self.highlighted_ids.contains(&clicked_id) {
            let targets: Vec<i64> = self.highlighted_ids.iter().copied().collect();
            for id in targets {
                set_checked_id(&mut self.checked_ids, id, new_checked);
            }
            self.anchor_id = Some(clicked_id);
        } else {
            set_checked_id(&mut self.checked_ids, clicked_id, new_checked);
            self.anchor_id = Some(clicked_id);
        }
    }

    /// Toggles checkboxes for all currently highlighted rows (`Space` key shortcut).
    /// Keeps `highlighted_ids` intact afterward.
    pub fn toggle_highlighted_checked(&mut self) {
        if self.highlighted_ids.is_empty() {
            return;
        }
        let all_already_checked = self
            .highlighted_ids
            .iter()
            .all(|id| self.checked_ids.contains(id));
        let targets: Vec<i64> = self.highlighted_ids.iter().copied().collect();
        for id in targets {
            set_checked_id(&mut self.checked_ids, id, !all_already_checked);
        }
    }
}

fn set_checked_id(set: &mut BTreeSet<i64>, id: i64, checked: bool) {
    if checked {
        set.insert(id);
    } else {
        set.remove(&id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shift_and_ctrl_row_click_selection_works_forward_backward_and_additive() {
        let visible = [10, 20, 30, 40, 50];
        let mut sel = MultiSelectState::default();

        // Plain click anchors on 20
        sel.handle_row_click(&visible, 20, false, false);
        assert_eq!(sel.highlighted_ids, BTreeSet::from([20]));
        assert_eq!(sel.anchor_id, Some(20));

        // Shift+click forward to 40 -> 20..=40, anchor stays on 20
        sel.handle_row_click(&visible, 40, true, false);
        assert_eq!(sel.highlighted_ids, BTreeSet::from([20, 30, 40]));
        assert_eq!(sel.anchor_id, Some(20));

        // Shift+click backward to 10 -> 10..=20
        sel.handle_row_click(&visible, 10, true, false);
        assert_eq!(sel.highlighted_ids, BTreeSet::from([10, 20]));

        // Ctrl+click toggles 50 ON and moves anchor to 50
        sel.handle_row_click(&visible, 50, false, true);
        assert_eq!(sel.highlighted_ids, BTreeSet::from([10, 20, 50]));
        assert_eq!(sel.anchor_id, Some(50));

        // Ctrl+Shift+click 30 adds 30..=50 while preserving 10 and 20
        sel.handle_row_click(&visible, 30, true, true);
        assert_eq!(sel.highlighted_ids, BTreeSet::from([10, 20, 30, 40, 50]));

        // Ctrl+click 20 toggles 20 OFF
        sel.handle_row_click(&visible, 20, false, true);
        assert_eq!(sel.highlighted_ids, BTreeSet::from([10, 30, 40, 50]));
    }

    #[test]
    fn checkbox_inside_highlight_toggles_all_and_preserves_highlight() {
        let visible = [1, 2, 3, 4, 5];
        let mut sel = MultiSelectState::default();

        sel.handle_row_click(&visible, 2, false, false);
        sel.handle_row_click(&visible, 4, true, false);
        assert_eq!(sel.highlighted_ids, BTreeSet::from([2, 3, 4]));

        // Tick checkbox on row 3 -> ticks 2, 3, 4 and keeps highlight
        sel.handle_checkbox_toggle(&visible, 3, true, false);
        assert_eq!(sel.checked_ids, BTreeSet::from([2, 3, 4]));
        assert_eq!(sel.highlighted_ids, BTreeSet::from([2, 3, 4]));

        // Untick checkbox on row 2 -> unticks 2, 3, 4 and still keeps highlight
        sel.handle_checkbox_toggle(&visible, 2, false, false);
        assert!(sel.checked_ids.is_empty());
        assert_eq!(sel.highlighted_ids, BTreeSet::from([2, 3, 4]));
    }

    #[test]
    fn direct_shift_checkbox_and_space_and_retain_visible() {
        let visible = [100, 200, 300, 400];
        let mut sel = MultiSelectState::default();

        // Tick 100 normally, then Shift+tick 300 directly
        sel.handle_checkbox_toggle(&visible, 100, true, false);
        sel.handle_checkbox_toggle(&visible, 300, true, true);
        assert_eq!(sel.checked_ids, BTreeSet::from([100, 200, 300]));

        // Space toggles highlighted rows cleanly
        sel.handle_row_click(&visible, 200, false, false);
        sel.handle_row_click(&visible, 400, true, false);
        // 200 & 300 checked, 400 unchecked -> Space ticks all of 200..=400
        sel.toggle_highlighted_checked();
        assert_eq!(sel.checked_ids, BTreeSet::from([100, 200, 300, 400]));
        // Space again unticks highlighted 200..=400 while leaving 100 ticked
        sel.toggle_highlighted_checked();
        assert_eq!(sel.checked_ids, BTreeSet::from([100]));

        // Pruning drops hidden IDs and clears hidden anchor
        sel.anchor_id = Some(400);
        sel.retain_visible(&[100, 200]);
        assert_eq!(sel.checked_ids, BTreeSet::from([100]));
        assert_eq!(sel.highlighted_ids, BTreeSet::from([200]));
        assert_eq!(sel.anchor_id, None);
    }

    #[test]
    fn step_and_jump_focus_support_keyboard_navigation_and_shift_range() {
        let visible = [10, 20, 30, 40, 50];
        let mut sel = MultiSelectState::default();

        // First step down starts at index 0
        assert_eq!(sel.step_focus(&visible, 1, false), Some((0, 10)));
        assert_eq!(sel.step_focus(&visible, 1, false), Some((1, 20)));
        assert_eq!(sel.focused_id(), Some(20));

        // Shift+Down twice extends from anchor 20 to 40
        assert_eq!(sel.step_focus(&visible, 1, true), Some((2, 30)));
        assert_eq!(sel.step_focus(&visible, 1, true), Some((3, 40)));
        assert_eq!(sel.highlighted_ids, BTreeSet::from([20, 30, 40]));

        // Shift+Up shrinks back to 20..=30
        assert_eq!(sel.step_focus(&visible, -1, true), Some((2, 30)));
        assert_eq!(sel.highlighted_ids, BTreeSet::from([20, 30]));

        // Jump to end with Shift extends to 50
        assert_eq!(sel.jump_focus(&visible, true, true), Some((4, 50)));
        assert_eq!(sel.highlighted_ids, BTreeSet::from([20, 30, 40, 50]));

        // Plain jump to start collapses highlight onto 10
        assert_eq!(sel.jump_focus(&visible, false, false), Some((0, 10)));
        assert_eq!(sel.highlighted_ids, BTreeSet::from([10]));
    }
}

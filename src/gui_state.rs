use crate::adapter::PlaybackItem;
use crate::catalog::{Language, Position, SearchHit};
use crate::favorites::FavoriteEntry;
use std::collections::BTreeSet;

/// Unified row view model shared by search results and favorite folder tables.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DialogueRow {
    pub adapter_id: String,
    pub language: Language,
    pub position: Position,
    pub speaker: String,
    pub text: String,
    pub position_label: String,
}

impl DialogueRow {
    pub fn from_search_hit(
        adapter_id: impl Into<String>,
        language: Language,
        position_label: String,
        hit: &SearchHit<'_>,
    ) -> Self {
        Self {
            adapter_id: adapter_id.into(),
            language,
            position: hit.position.clone(),
            speaker: hit.speaker.to_owned(),
            text: hit.text.to_owned(),
            position_label,
        }
    }

    pub fn from_favorite(entry: &FavoriteEntry, position_label: String) -> Self {
        Self {
            adapter_id: entry.adapter_id.clone(),
            language: entry.language,
            position: entry.position.clone(),
            speaker: entry.speaker.clone(),
            text: entry.text.clone(),
            position_label,
        }
    }

    pub fn to_playback_item(&self) -> PlaybackItem {
        PlaybackItem {
            position: self.position.clone(),
            speaker: self.speaker.clone(),
            text: self.text.clone(),
            language: Some(self.language),
        }
    }

    pub fn to_favorite_entry(&self, added_at_ms: u64) -> FavoriteEntry {
        FavoriteEntry {
            adapter_id: self.adapter_id.clone(),
            language: self.language,
            position: self.position.clone(),
            speaker: self.speaker.clone(),
            text: self.text.clone(),
            added_at_ms,
        }
    }
}

/// Multi-selection state machine supporting single click, Ctrl+click, Shift+range, and checkboxes.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TableSelection {
    selected: BTreeSet<usize>,
    anchor: Option<usize>,
    focused: Option<usize>,
}

impl TableSelection {
    pub fn click_row(&mut self, index: usize, ctrl: bool, shift: bool, total: usize) {
        if index >= total {
            return;
        }
        if shift {
            let anchor = self.anchor.filter(|&a| a < total).unwrap_or(index);
            if !ctrl {
                self.selected.clear();
            }
            let (start, end) = if anchor <= index {
                (anchor, index)
            } else {
                (index, anchor)
            };
            for i in start..=end {
                self.selected.insert(i);
            }
            if self.anchor.is_none_or(|a| a >= total) {
                self.anchor = Some(index);
            }
            self.focused = Some(index);
        } else if ctrl {
            if !self.selected.remove(&index) {
                self.selected.insert(index);
            }
            self.anchor = Some(index);
            self.focused = Some(index);
        } else {
            self.selected.clear();
            self.selected.insert(index);
            self.anchor = Some(index);
            self.focused = Some(index);
        }
    }

    pub fn toggle_checkbox(&mut self, index: usize, total: usize) {
        if index >= total {
            return;
        }
        if !self.selected.remove(&index) {
            self.selected.insert(index);
        }
        self.anchor = Some(index);
        self.focused = Some(index);
    }

    pub fn select_all(&mut self, total: usize) {
        self.selected = (0..total).collect();
        self.anchor = total.checked_sub(1).map(|_| 0);
        self.focused = total.checked_sub(1).map(|_| 0);
    }

    pub fn clear(&mut self) {
        self.selected.clear();
        self.anchor = None;
        self.focused = None;
    }

    pub fn retain_in_bounds(&mut self, total: usize) {
        self.selected.retain(|&i| i < total);
        if self.anchor.is_some_and(|a| a >= total) {
            self.anchor = None;
        }
        if self.focused.is_some_and(|f| f >= total) {
            self.focused = None;
        }
    }

    pub fn set_selected_indices(&mut self, indices: Vec<usize>, total: usize) {
        self.selected = indices.into_iter().filter(|&i| i < total).collect();
        self.anchor = self.selected.iter().next().copied();
        self.focused = self.anchor;
    }

    pub fn selected_indices(&self) -> Vec<usize> {
        self.selected.iter().copied().collect()
    }

    pub fn is_selected(&self, index: usize) -> bool {
        self.selected.contains(&index)
    }

    pub fn len(&self) -> usize {
        self.selected.len()
    }

    pub fn is_empty(&self) -> bool {
        self.selected.is_empty()
    }

    pub fn is_all_selected(&self, total: usize) -> bool {
        total > 0 && self.selected.len() == total
    }

    pub fn focused(&self) -> Option<usize> {
        self.focused
    }
}

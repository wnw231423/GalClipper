use crate::adapter::PlaybackItem;
use crate::catalog::{Language, Position};
use std::collections::{BTreeSet, HashSet};
use std::env;
use std::error::Error;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct FavoriteEntry {
    pub adapter_id: String,
    pub language: Language,
    pub position: Position,
    pub speaker: String,
    pub text: String,
    pub added_at_ms: u64,
}

impl FavoriteEntry {
    pub fn to_playback_item(&self) -> PlaybackItem {
        PlaybackItem {
            position: self.position.clone(),
            speaker: self.speaker.clone(),
            text: self.text.clone(),
            language: Some(self.language),
        }
    }

    pub fn matches_key(&self, adapter_id: &str, position: &Position, language: Language) -> bool {
        self.adapter_id == adapter_id && self.position == *position && self.language == language
    }
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct FavoriteFolder {
    pub id: String,
    pub name: String,
    pub items: Vec<FavoriteEntry>,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct FavoritesStore {
    pub version: u32,
    pub folders: Vec<FavoriteFolder>,
}

impl Default for FavoritesStore {
    fn default() -> Self {
        Self {
            version: 1,
            folders: vec![FavoriteFolder {
                id: "default".to_owned(),
                name: "默认收藏夹".to_owned(),
                items: Vec::new(),
            }],
        }
    }
}

/// Returns the default favorites JSON path (`GALC_FAVORITES` overrides `%LOCALAPPDATA%\GalClipper\favorites.json`).
pub fn default_favorites_path() -> Result<PathBuf, String> {
    if let Some(path) = env::var_os("GALC_FAVORITES").filter(|s| !s.is_empty()) {
        return Ok(PathBuf::from(path));
    }
    env::var_os("LOCALAPPDATA")
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .map(|p| p.join("GalClipper").join("favorites.json"))
        .ok_or_else(|| "找不到 LOCALAPPDATA，请设置 GALC_FAVORITES 指定收藏夹存储路径".into())
}

pub fn current_unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

impl FavoritesStore {
    /// Loads favorites from `path`, returning `Self::default()` if the file does not exist yet.
    pub fn load_or_default(path: &Path) -> Result<Self, Box<dyn Error>> {
        if !path.is_file() {
            return Ok(Self::default());
        }
        let raw = fs::read_to_string(path)
            .map_err(|e| format!("读取收藏夹文件 {} 失败：{e}", path.display()))?;
        let trimmed = raw.trim_start_matches('\u{feff}');
        let store: Self = serde_json::from_str(trimmed)
            .map_err(|e| format!("解析收藏夹文件 {} 失败：{e}", path.display()))?;
        Ok(store)
    }

    /// Atomically persists the store as pretty-printed JSON.
    pub fn save(&self, path: &Path) -> Result<(), Box<dyn Error>> {
        if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
            fs::create_dir_all(parent)?;
        }
        let seq = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let tmp = path.with_extension(format!("json.{}.{seq}.tmp", std::process::id()));
        let json = serde_json::to_string_pretty(self)?;
        if let Err(err) = fs::write(&tmp, json) {
            let _ = fs::remove_file(&tmp);
            return Err(err.into());
        }
        if let Err(err) = fs::rename(&tmp, path) {
            let _ = fs::remove_file(&tmp);
            return Err(err.into());
        }
        Ok(())
    }

    pub fn folder(&self, folder_id: &str) -> Option<&FavoriteFolder> {
        self.folders.iter().find(|f| f.id == folder_id)
    }

    fn folder_mut(&mut self, folder_id: &str) -> Result<&mut FavoriteFolder, String> {
        self.folders
            .iter_mut()
            .find(|f| f.id == folder_id)
            .ok_or_else(|| format!("找不到收藏夹：{folder_id}"))
    }

    pub fn create_folder(&mut self, name: &str) -> Result<String, String> {
        let trimmed = name.trim();
        if trimmed.is_empty() {
            return Err("收藏夹名称不能为空".into());
        }
        if self.folders.iter().any(|f| f.name == trimmed) {
            return Err(format!("收藏夹“{trimmed}”已存在"));
        }
        let id = self.next_unique_id();
        self.folders.push(FavoriteFolder {
            id: id.clone(),
            name: trimmed.to_owned(),
            items: Vec::new(),
        });
        Ok(id)
    }

    pub fn rename_folder(&mut self, folder_id: &str, new_name: &str) -> Result<(), String> {
        let trimmed = new_name.trim();
        if trimmed.is_empty() {
            return Err("收藏夹名称不能为空".into());
        }
        if !self.folders.iter().any(|f| f.id == folder_id) {
            return Err(format!("找不到收藏夹：{folder_id}"));
        }
        if self
            .folders
            .iter()
            .any(|f| f.id != folder_id && f.name == trimmed)
        {
            return Err(format!("收藏夹“{trimmed}”已存在"));
        }
        let folder = self.folder_mut(folder_id)?;
        folder.name = trimmed.to_owned();
        Ok(())
    }

    pub fn delete_folder(&mut self, folder_id: &str) -> Result<(), String> {
        let idx = self
            .folders
            .iter()
            .position(|f| f.id == folder_id)
            .ok_or_else(|| format!("找不到收藏夹：{folder_id}"))?;
        self.folders.remove(idx);
        Ok(())
    }

    /// Appends `entries` into `folder_id`, skipping duplicates inside that folder.
    /// Returns `(added_count, skipped_count)`.
    pub fn add_items(
        &mut self,
        folder_id: &str,
        entries: Vec<FavoriteEntry>,
    ) -> Result<(usize, usize), String> {
        let folder = self.folder_mut(folder_id)?;
        let mut added = 0;
        let mut skipped = 0;
        for entry in entries {
            if folder
                .items
                .iter()
                .any(|existing| existing.matches_key(&entry.adapter_id, &entry.position, entry.language))
            {
                skipped += 1;
            } else {
                folder.items.push(entry);
                added += 1;
            }
        }
        Ok((added, skipped))
    }

    /// Removes entries at 0-based `indices` from `folder_id` and returns the number removed.
    pub fn remove_items_by_indices(
        &mut self,
        folder_id: &str,
        indices: &[usize],
    ) -> Result<usize, String> {
        let folder = self.folder_mut(folder_id)?;
        let targets: HashSet<usize> = indices
            .iter()
            .copied()
            .filter(|&i| i < folder.items.len())
            .collect();
        if targets.is_empty() {
            return Ok(0);
        }
        let before = folder.items.len();
        let mut idx = 0usize;
        folder.items.retain(|_| {
            let keep = !targets.contains(&idx);
            idx += 1;
            keep
        });
        Ok(before - folder.items.len())
    }

    /// Moves the item at `from` to `to` (clamped to valid bounds) inside `folder_id`.
    /// Returns the resulting index.
    pub fn move_item(&mut self, folder_id: &str, from: usize, to: usize) -> Result<usize, String> {
        let folder = self.folder_mut(folder_id)?;
        if from >= folder.items.len() {
            return Err(format!("无效的收藏条目索引：{from}"));
        }
        let target = to.min(folder.items.len() - 1);
        if from != target {
            let item = folder.items.remove(from);
            folder.items.insert(target, item);
        }
        Ok(target)
    }

    /// Moves all selected items up by one slot while preserving their relative order.
    /// Returns the new 0-based indices of those items sorted ascending.
    pub fn move_items_up(
        &mut self,
        folder_id: &str,
        indices: &[usize],
    ) -> Result<Vec<usize>, String> {
        let folder = self.folder_mut(folder_id)?;
        let len = folder.items.len();
        let sorted: BTreeSet<usize> = indices.iter().copied().filter(|&i| i < len).collect();
        if sorted.is_empty() {
            return Ok(Vec::new());
        }
        let mut moved_set = HashSet::with_capacity(sorted.len());
        let mut new_indices = Vec::with_capacity(sorted.len());
        for idx in sorted {
            if idx > 0 && !moved_set.contains(&(idx - 1)) {
                folder.items.swap(idx - 1, idx);
                moved_set.insert(idx - 1);
                new_indices.push(idx - 1);
            } else {
                moved_set.insert(idx);
                new_indices.push(idx);
            }
        }
        Ok(new_indices)
    }

    /// Moves all selected items down by one slot while preserving their relative order.
    /// Returns the new 0-based indices of those items sorted ascending.
    pub fn move_items_down(
        &mut self,
        folder_id: &str,
        indices: &[usize],
    ) -> Result<Vec<usize>, String> {
        let folder = self.folder_mut(folder_id)?;
        let len = folder.items.len();
        let sorted: BTreeSet<usize> = indices.iter().copied().filter(|&i| i < len).collect();
        if sorted.is_empty() {
            return Ok(Vec::new());
        }
        let mut moved_set = HashSet::with_capacity(sorted.len());
        let mut new_indices = Vec::with_capacity(sorted.len());
        for idx in sorted.into_iter().rev() {
            if idx + 1 < len && !moved_set.contains(&(idx + 1)) {
                folder.items.swap(idx, idx + 1);
                moved_set.insert(idx + 1);
                new_indices.push(idx + 1);
            } else {
                moved_set.insert(idx);
                new_indices.push(idx);
            }
        }
        new_indices.sort_unstable();
        Ok(new_indices)
    }

    /// Moves all selected items to the top of `folder_id`, keeping relative order.
    /// Returns their new 0-based indices (`0..selected.len()`).
    pub fn move_items_to_top(
        &mut self,
        folder_id: &str,
        indices: &[usize],
    ) -> Result<Vec<usize>, String> {
        let folder = self.folder_mut(folder_id)?;
        let len = folder.items.len();
        let selected_set: HashSet<usize> = indices.iter().copied().filter(|&i| i < len).collect();
        if selected_set.is_empty() {
            return Ok(Vec::new());
        }
        let mut selected = Vec::with_capacity(selected_set.len());
        let mut rest = Vec::with_capacity(len - selected_set.len());
        for (idx, item) in folder.items.drain(..).enumerate() {
            if selected_set.contains(&idx) {
                selected.push(item);
            } else {
                rest.push(item);
            }
        }
        let selected_len = selected.len();
        selected.extend(rest);
        folder.items = selected;
        Ok((0..selected_len).collect())
    }

    /// Moves all selected items to the bottom of `folder_id`, keeping relative order.
    /// Returns their new 0-based indices (`rest.len()..total`).
    pub fn move_items_to_bottom(
        &mut self,
        folder_id: &str,
        indices: &[usize],
    ) -> Result<Vec<usize>, String> {
        let folder = self.folder_mut(folder_id)?;
        let len = folder.items.len();
        let selected_set: HashSet<usize> = indices.iter().copied().filter(|&i| i < len).collect();
        if selected_set.is_empty() {
            return Ok(Vec::new());
        }
        let mut selected = Vec::with_capacity(selected_set.len());
        let mut rest = Vec::with_capacity(len - selected_set.len());
        for (idx, item) in folder.items.drain(..).enumerate() {
            if selected_set.contains(&idx) {
                selected.push(item);
            } else {
                rest.push(item);
            }
        }
        let rest_len = rest.len();
        rest.extend(selected);
        let total = rest.len();
        folder.items = rest;
        Ok((rest_len..total).collect())
    }

    /// Moves all selected items (preserving their relative order) to the slot immediately
    /// before `insert_before` (`0..=len`) inside `folder_id`.
    /// Returns the new 0-based indices of the moved items.
    pub fn move_items_to_index(
        &mut self,
        folder_id: &str,
        indices: &[usize],
        insert_before: usize,
    ) -> Result<Vec<usize>, String> {
        let folder = self.folder_mut(folder_id)?;
        let len = folder.items.len();
        let selected_set: HashSet<usize> = indices.iter().copied().filter(|&i| i < len).collect();
        if selected_set.is_empty() {
            return Ok(Vec::new());
        }
        let clamped = insert_before.min(len);
        let mut before = Vec::with_capacity(clamped);
        let mut selected = Vec::with_capacity(selected_set.len());
        let mut after = Vec::with_capacity(len.saturating_sub(clamped));
        for (idx, item) in folder.items.drain(..).enumerate() {
            if selected_set.contains(&idx) {
                selected.push(item);
            } else if idx < clamped {
                before.push(item);
            } else {
                after.push(item);
            }
        }
        let start = before.len();
        let moved_len = selected.len();
        before.extend(selected);
        before.extend(after);
        folder.items = before;
        Ok((start..start + moved_len).collect())
    }

    /// Returns IDs of all folders currently containing `(adapter_id, position, language)`.
    pub fn folders_containing(
        &self,
        adapter_id: &str,
        position: &Position,
        language: Language,
    ) -> Vec<&str> {
        self.folders
            .iter()
            .filter(|folder| {
                folder
                    .items
                    .iter()
                    .any(|entry| entry.matches_key(adapter_id, position, language))
            })
            .map(|folder| folder.id.as_str())
            .collect()
    }

    /// Synchronizes `entry`'s membership across all folders so it belongs to exactly `target_folder_ids`.
    /// Validates all target IDs before mutating any folder, and returns `(added_count, removed_count)`.
    pub fn sync_entry_folders(
        &mut self,
        entry: &FavoriteEntry,
        target_folder_ids: &[String],
    ) -> Result<(usize, usize), String> {
        let mut target_set = HashSet::with_capacity(target_folder_ids.len());
        for id in target_folder_ids {
            if !self.folders.iter().any(|f| &f.id == id) {
                return Err(format!("找不到收藏夹：{id}"));
            }
            target_set.insert(id.as_str());
        }

        let mut added = 0usize;
        let mut removed = 0usize;
        for folder in &mut self.folders {
            let should_have = target_set.contains(folder.id.as_str());
            if should_have {
                let already = folder.items.iter().any(|existing| {
                    existing.matches_key(&entry.adapter_id, &entry.position, entry.language)
                });
                if !already {
                    folder.items.push(entry.clone());
                    added += 1;
                }
            } else {
                let before = folder.items.len();
                folder.items.retain(|existing| {
                    !existing.matches_key(&entry.adapter_id, &entry.position, entry.language)
                });
                removed += before - folder.items.len();
            }
        }
        Ok((added, removed))
    }

    /// Adds `entries` into each folder in `folder_ids` (deduplicated per folder).
    /// Returns cumulative `(added_count, skipped_count)`.
    pub fn add_items_to_folders(
        &mut self,
        folder_ids: &[String],
        entries: &[FavoriteEntry],
    ) -> Result<(usize, usize), String> {
        if folder_ids.is_empty() {
            return Err("请至少选择一个目标收藏夹".into());
        }
        let mut unique_ids = Vec::with_capacity(folder_ids.len());
        for id in folder_ids {
            if !self.folders.iter().any(|f| &f.id == id) {
                return Err(format!("找不到收藏夹：{id}"));
            }
            if !unique_ids.iter().any(|seen: &&String| *seen == id) {
                unique_ids.push(id);
            }
        }

        let mut total_added = 0usize;
        let mut total_skipped = 0usize;
        for id in unique_ids {
            let (added, skipped) = self.add_items(id, entries.to_vec())?;
            total_added += added;
            total_skipped += skipped;
        }
        Ok((total_added, total_skipped))
    }

    fn next_unique_id(&self) -> String {
        let base = current_unix_ms();
        let mut seq = 1usize;
        loop {
            let candidate = format!("folder-{base}-{seq}");
            if !self.folders.iter().any(|f| f.id == candidate) {
                return candidate;
            }
            seq += 1;
        }
    }
}

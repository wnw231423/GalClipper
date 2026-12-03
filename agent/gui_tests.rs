use galclipper::{FavoriteEntry, FavoritesStore, Language, Position, TableSelection};
use std::fs;
use std::num::NonZeroU32;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

fn unique_temp_dir(prefix: &str) -> PathBuf {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    std::env::temp_dir().join(format!("{prefix}-{stamp}-{}", std::process::id()))
}

fn sample_entry(text_idx: u32, language: Language, speaker: &str, text: &str) -> FavoriteEntry {
    FavoriteEntry {
        adapter_id: "dracuriot".into(),
        language,
        position: Position {
            storage: "sample.ks".into(),
            label: "*dummy1".into(),
            text_index: NonZeroU32::new(text_idx).unwrap(),
        },
        speaker: speaker.into(),
        text: text.into(),
        added_at_ms: 1700000000000 + u64::from(text_idx),
    }
}

#[test]
fn favorites_store_manages_folders_entries_and_atomic_persistence() {
    let store_default = FavoritesStore::default();
    assert_eq!(store_default.folders.len(), 1);
    assert_eq!(store_default.folders[0].id, "default");
    assert_eq!(store_default.folders[0].name, "默认收藏夹");

    let mut store = store_default;
    // Empty and duplicate folder names are rejected.
    assert!(store.create_folder("   ").is_err());
    assert!(store.create_folder("默认收藏夹").is_err());

    let combat_id = store.create_folder("名场面").unwrap();
    let voice_id = store.create_folder("语音精选").unwrap();
    assert_ne!(combat_id, voice_id);
    assert!(store.create_folder("名场面").is_err());

    let e1 = sample_entry(8, Language::SimplifiedChinese, "美羽", "「早上好，佑斗」");
    let e2 = sample_entry(12, Language::SimplifiedChinese, "梓", "「这是宿管的命令！」");
    let e2_ja = sample_entry(12, Language::Japanese, "梓", "「寮長命令！」");

    // Same-folder duplicates skipped; different language at same position is distinct.
    assert_eq!(
        store
            .add_items("default", vec![e1.clone(), e2.clone(), e1.clone()])
            .unwrap(),
        (2, 1)
    );
    assert_eq!(
        store
            .add_items(&combat_id, vec![e2.clone(), e2_ja.clone()])
            .unwrap(),
        (2, 0)
    );
    assert_eq!(store.folders[0].items.len(), 2);

    // Check cross-folder membership query.
    let containing = store.folders_containing("dracuriot", &e2.position, Language::SimplifiedChinese);
    assert_eq!(containing, vec!["default", combat_id.as_str()]);

    // Rename validation & success.
    assert!(store.rename_folder(&combat_id, "").is_err());
    assert!(store.rename_folder(&combat_id, "默认收藏夹").is_err());
    store.rename_folder(&combat_id, "高能台词").unwrap();
    assert_eq!(store.folder(&combat_id).unwrap().name, "高能台词");

    // Unfavorite selected entries by index.
    assert_eq!(
        store.remove_items_by_indices("default", &[0, 99]).unwrap(),
        1
    );
    assert_eq!(store.folder("default").unwrap().items, vec![e2]);

    // Delete folder.
    store.delete_folder(&voice_id).unwrap();
    assert!(store.folder(&voice_id).is_none());
    assert!(store.delete_folder("missing").is_err());

    // Persistence round-trip.
    let dir = unique_temp_dir("galc-favorites-test");
    let path = dir.join("nested").join("favorites.json");
    assert_eq!(
        FavoritesStore::load_or_default(&path).unwrap(),
        FavoritesStore::default()
    );
    store.save(&path).unwrap();
    assert_eq!(FavoritesStore::load_or_default(&path).unwrap(), store);

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn favorites_store_syncs_multiple_folders_and_preserves_v1_compatibility() {
    let mut store = FavoritesStore::default();
    let f2 = store.create_folder("宿舍长").unwrap();
    let f3 = store.create_folder("名台词").unwrap();

    let e1 = sample_entry(10, Language::Japanese, "梓", "「寮長命令！」");
    let e2 = sample_entry(20, Language::Japanese, "美羽・梓", "「いっしょ！」");

    // Multi-folder add for e1 (into default + f2).
    assert_eq!(
        store
            .sync_entry_folders(&e1, &["default".into(), f2.clone()])
            .unwrap(),
        (2, 0)
    );
    assert_eq!(
        store.folders_containing("dracuriot", &e1.position, Language::Japanese),
        vec!["default", f2.as_str()]
    );

    // Edit folders for e1: remove from default, keep f2, add f3.
    assert_eq!(
        store
            .sync_entry_folders(&e1, &[f2.clone(), f3.clone()])
            .unwrap(),
        (1, 1)
    );
    assert_eq!(
        store.folders_containing("dracuriot", &e1.position, Language::Japanese),
        vec![f2.as_str(), f3.as_str()]
    );

    // No-op sync reports (0, 0).
    assert_eq!(
        store
            .sync_entry_folders(&e1, &[f2.clone(), f3.clone()])
            .unwrap(),
        (0, 0)
    );

    // Invalid target folder leaves store untouched.
    assert!(
        store
            .sync_entry_folders(&e1, &[f2.clone(), "missing".into()])
            .is_err()
    );
    assert_eq!(
        store.folders_containing("dracuriot", &e1.position, Language::Japanese),
        vec![f2.as_str(), f3.as_str()]
    );

    // Clear all folders removes everywhere.
    assert_eq!(store.sync_entry_folders(&e1, &[]).unwrap(), (0, 2));
    assert!(
        store
            .folders_containing("dracuriot", &e1.position, Language::Japanese)
            .is_empty()
    );

    // Batch add to multiple folders deduplicates independently per folder.
    assert_eq!(
        store
            .add_items_to_folders(&[f2.clone(), f3.clone()], &[e1.clone(), e2.clone()])
            .unwrap(),
        (4, 0)
    );
    assert_eq!(
        store
            .add_items_to_folders(&[f2.clone(), f3.clone()], &[e1])
            .unwrap(),
        (0, 2)
    );
    assert!(store.add_items_to_folders(&[], &[e2]).is_err());

    // Backwards-compatibility with existing v1 favorites.json payloads.
    let legacy_json = r#"{
  "version": 1,
  "folders": [
    {
      "id": "folder-1796292160694-1",
      "name": "宿舍长",
      "items": [
        {
          "adapter_id": "dracuriot",
          "language": "Japanese",
          "position": {
            "storage": "x_★本編－その１（住居）.ks",
            "label": "*dummy1",
            "text_index": 466
          },
          "speaker": "梓",
          "text": "「テスト」",
          "added_at_ms": 1796292127558
        }
      ]
    }
  ]
}"#;
    let dir = unique_temp_dir("galc-fav-compat");
    fs::create_dir_all(&dir).unwrap();
    let legacy_path = dir.join("favorites.json");
    fs::write(&legacy_path, legacy_json).unwrap();
    let loaded = FavoritesStore::load_or_default(&legacy_path).unwrap();
    assert_eq!(loaded.version, 1);
    assert_eq!(loaded.folders.len(), 1);
    assert_eq!(loaded.folders[0].items[0].position.text_index.get(), 466);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn table_selection_supports_single_ctrl_shift_checkbox_and_bounds() {
    let mut sel = TableSelection::default();
    assert!(sel.is_empty());
    assert!(!sel.is_all_selected(0));

    // Plain click selects single row and sets anchor.
    sel.click_row(2, false, false, 6);
    assert_eq!(sel.selected_indices(), vec![2]);
    assert_eq!(sel.focused(), Some(2));

    // Shift+click forward range.
    sel.click_row(5, false, true, 6);
    assert_eq!(sel.selected_indices(), vec![2, 3, 4, 5]);

    // Shift+click backward range from original anchor (2 -> 0).
    sel.click_row(0, false, true, 6);
    assert_eq!(sel.selected_indices(), vec![0, 1, 2]);

    // Ctrl+click toggles individual entries while keeping existing selection.
    sel.click_row(4, true, false, 6);
    assert_eq!(sel.selected_indices(), vec![0, 1, 2, 4]);
    sel.click_row(1, true, false, 6);
    assert_eq!(sel.selected_indices(), vec![0, 2, 4]);

    // Checkbox toggles without clearing others.
    sel.toggle_checkbox(3, 6);
    assert_eq!(sel.selected_indices(), vec![0, 2, 3, 4]);
    sel.toggle_checkbox(2, 6);
    assert_eq!(sel.selected_indices(), vec![0, 3, 4]);

    // Bounds retention when rows shrink.
    sel.retain_in_bounds(4);
    assert_eq!(sel.selected_indices(), vec![0, 3]);

    // Select all & clear.
    sel.select_all(4);
    assert!(sel.is_all_selected(4));
    assert_eq!(sel.selected_indices(), vec![0, 1, 2, 3]);
    sel.clear();
    assert!(sel.is_empty());
    assert_eq!(sel.focused(), None);

    // Explicit replacement selection (used after favorite item reordering).
    sel.set_selected_indices(vec![2, 0, 99], 4);
    assert_eq!(sel.selected_indices(), vec![0, 2]);
    assert_eq!(sel.focused(), Some(0));
}

#[test]
fn favorites_store_reorders_single_and_multiple_items_preserving_persistence() {
    let mut store = FavoritesStore::default();
    let e0 = sample_entry(1, Language::Japanese, "梓", "line-0");
    let e1 = sample_entry(2, Language::SimplifiedChinese, "梓", "line-1");
    let e2 = sample_entry(3, Language::English, "Azusa", "line-2");
    let e3 = sample_entry(4, Language::TraditionalChinese, "梓", "line-3");
    store
        .add_items("default", vec![e0.clone(), e1.clone(), e2.clone(), e3.clone()])
        .unwrap();

    // move_item clamps bounds and validates source index.
    assert!(store.move_item("missing", 0, 1).is_err());
    assert!(store.move_item("default", 9, 0).is_err());
    assert_eq!(store.move_item("default", 0, 99).unwrap(), 3);
    assert_eq!(store.move_item("default", 3, 0).unwrap(), 0);
    let ids = |s: &FavoritesStore| -> Vec<u32> {
        s.folder("default")
            .unwrap()
            .items
            .iter()
            .map(|e| e.position.text_index.get())
            .collect()
    };
    assert_eq!(ids(&store), vec![1, 2, 3, 4]);

    // Move non-contiguous [1, 3] up -> [0, 2] -> [2, 1, 4, 3].
    assert_eq!(store.move_items_up("default", &[3, 1]).unwrap(), vec![0, 2]);
    assert_eq!(ids(&store), vec![2, 1, 4, 3]);

    // Leading contiguous block [0, 1] cannot move up further.
    assert_eq!(store.move_items_up("default", &[0, 1]).unwrap(), vec![0, 1]);
    assert_eq!(ids(&store), vec![2, 1, 4, 3]);

    // Move [0, 2] down -> [1, 3] -> [1, 2, 3, 4].
    assert_eq!(store.move_items_down("default", &[0, 2]).unwrap(), vec![1, 3]);
    assert_eq!(ids(&store), vec![1, 2, 3, 4]);

    // Trailing contiguous block [2, 3] stays at bottom.
    assert_eq!(store.move_items_down("default", &[2, 3]).unwrap(), vec![2, 3]);
    assert_eq!(ids(&store), vec![1, 2, 3, 4]);

    // Move [1, 3] to top -> [2, 4, 1, 3], selection becomes [0, 1].
    assert_eq!(store.move_items_to_top("default", &[3, 1]).unwrap(), vec![0, 1]);
    assert_eq!(ids(&store), vec![2, 4, 1, 3]);

    // Move [0, 2] to bottom -> [4, 3, 2, 1], selection becomes [2, 3].
    assert_eq!(
        store.move_items_to_bottom("default", &[0, 2]).unwrap(),
        vec![2, 3]
    );
    assert_eq!(ids(&store), vec![4, 3, 2, 1]);

    // Persist and reload keeps the manually adjusted order.
    let dir = unique_temp_dir("galc-fav-reorder-test");
    let path = dir.join("favorites.json");
    store.save(&path).unwrap();
    let reloaded = FavoritesStore::load_or_default(&path).unwrap();
    assert_eq!(ids(&reloaded), vec![4, 3, 2, 1]);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn favorites_store_moves_items_to_drag_insertion_slot() {
    let mut store = FavoritesStore::default();
    let e0 = sample_entry(1, Language::Japanese, "梓", "line-0");
    let e1 = sample_entry(2, Language::SimplifiedChinese, "梓", "line-1");
    let e2 = sample_entry(3, Language::English, "Azusa", "line-2");
    let e3 = sample_entry(4, Language::TraditionalChinese, "梓", "line-3");
    store
        .add_items("default", vec![e0, e1, e2, e3])
        .unwrap();

    let ids = |s: &FavoritesStore| -> Vec<u32> {
        s.folder("default")
            .unwrap()
            .items
            .iter()
            .map(|e| e.position.text_index.get())
            .collect()
    };

    assert!(store.move_items_to_index("missing", &[0], 1).is_err());
    assert_eq!(store.move_items_to_index("default", &[], 2).unwrap(), Vec::<usize>::new());

    // Drag single row 0 before row 3 -> [2, 3, 1, 4], moved item now at [2].
    assert_eq!(
        store.move_items_to_index("default", &[0], 3).unwrap(),
        vec![2]
    );
    assert_eq!(ids(&store), vec![2, 3, 1, 4]);

    // Dragged onto its own top/bottom edge (2 or 3) keeps order unchanged.
    assert_eq!(
        store.move_items_to_index("default", &[2], 2).unwrap(),
        vec![2]
    );
    assert_eq!(ids(&store), vec![2, 3, 1, 4]);
    assert_eq!(
        store.move_items_to_index("default", &[2], 3).unwrap(),
        vec![2]
    );
    assert_eq!(ids(&store), vec![2, 3, 1, 4]);

    // Drag non-contiguous [1, 3] (entries 3 and 4) before slot 1 -> [2, 3, 4, 1].
    assert_eq!(
        store.move_items_to_index("default", &[3, 1], 1).unwrap(),
        vec![1, 2]
    );
    assert_eq!(ids(&store), vec![2, 3, 4, 1]);

    // Drag [2, 3] (entries 4 and 1) to top (slot 0) -> [4, 1, 2, 3].
    assert_eq!(
        store.move_items_to_index("default", &[2, 3], 0).unwrap(),
        vec![0, 1]
    );
    assert_eq!(ids(&store), vec![4, 1, 2, 3]);

    // Drag [0, 2] (entries 4 and 2) to bottom (clamped 99) -> [1, 3, 4, 2].
    assert_eq!(
        store.move_items_to_index("default", &[0, 2], 99).unwrap(),
        vec![2, 3]
    );
    assert_eq!(ids(&store), vec![1, 3, 4, 2]);

    // Persist and reload keeps dragged order.
    let dir = unique_temp_dir("galc-fav-drag-test");
    let path = dir.join("favorites.json");
    store.save(&path).unwrap();
    let reloaded = FavoritesStore::load_or_default(&path).unwrap();
    assert_eq!(ids(&reloaded), vec![1, 3, 4, 2]);
    let _ = fs::remove_dir_all(&dir);
}

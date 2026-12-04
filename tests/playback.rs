use galclipper::dracuriot::play::{
    encode_display_tsv, encode_playlist_items_tsv, encode_playlist_tsv, encode_runtime_tsv,
    encode_subtitle_tsv, encode_transition_tsv, encode_utf16le_bom, generate_playlist_ks,
    parse_runtime_event, parse_steam_autocloud_account_id, resolve_game_executable,
    seed_isolated_save_data,
};
use galclipper::dracuriot::{
    DRACURIOT_OPTIONS, DracuRiotAdapter, OPT_BILINGUAL, OPT_PLAY_LANGUAGE, OPT_SUB_LANGUAGE,
    PlaybackLanguage, SubtitleConfig, resolve_subtitle,
};
use galclipper::games::other::OtherGameAdapter;
use galclipper::recorder::{
    clip_filename, compute_export_scale_filter, format_manifest_json,
    wasapi_loopback::compute_silence_frames_to_pad,
    win32_window::{ClientCrop, compute_crop_from_rects},
};
use galclipper::{
    AdapterStatus, AppConfig, CatalogEntry, CatalogWriter, ClipRecord, DisplayTarget, FfmpegSource,
    GameAdapter, GameDescriptor, GameOptionKind, GameOptionSpec, GameOptionValues, GameRegistry,
    IndexSummary, Language, PlaybackEvent, PlaybackItem, PlaybackMode, PlaybackObserver,
    PlaybackOptions, PlaybackOutcome, PlaybackPlan, PlaybackSession, Position, RecorderOptions,
    RecordingHint, RuntimeTuning, TransitionConfig, TransitionKind, default_registry,
    option_is_visible, parse_selection, resolve_ffmpeg_with_roots, search, select_positions,
    validate_option_values, workflow,
};
use std::error::Error;
use std::fs;
use std::num::NonZeroU32;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const LINES: &str = "a.ks\t*intro\t8\t美羽\t\t「おはよう」\tMiu\tGood morning\t美羽\t早上好\t美羽\t早安\n\
                     b.ks\t*other\t1\t美羽\t\t「おはよう」\tMiu\tGood morning\t美羽\t早上好2\t美羽\t早安\n\
                     c.ks\t*next\t15\t美羽\t\t「おはよう」\tMiu\tGood morning\t美羽\t早上好3\t美羽\t早安\n\
                     d.ks\t*end\t4\t美羽\t\t「おはよう」\tMiu\tGood morning\t美羽\t早上好4\t美羽\t早安";

fn unique_temp_dir(prefix: &str) -> PathBuf {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    std::env::temp_dir().join(format!("{prefix}-{stamp}-{}", std::process::id()))
}

#[test]
fn parses_multi_selection_ranges_and_deduplicates_in_order() {
    assert_eq!(parse_selection("", 4).unwrap(), Vec::<usize>::new());
    assert_eq!(parse_selection("  q  ", 4).unwrap(), Vec::<usize>::new());
    assert_eq!(parse_selection("all", 4).unwrap(), vec![0, 1, 2, 3]);
    assert_eq!(parse_selection("*", 4).unwrap(), vec![0, 1, 2, 3]);
    assert_eq!(parse_selection("3, 1，3; 2-4", 4).unwrap(), vec![2, 0, 1, 3]);
    assert_eq!(parse_selection("4~2", 4).unwrap(), vec![3, 2, 1]);
    assert_eq!(parse_selection("2..3 1", 4).unwrap(), vec![1, 2, 0]);
}

#[test]
fn rejects_invalid_selection_specs() {
    assert!(parse_selection("0", 4).is_err());
    assert!(parse_selection("5", 4).is_err());
    assert!(parse_selection("1-", 4).is_err());
    assert!(parse_selection("-2", 4).is_err());
    assert!(parse_selection("1-2-3", 4).is_err());
    assert!(parse_selection("abc", 4).is_err());
    assert!(parse_selection("1", 0).is_err());
}

#[test]
fn selects_positions_in_chosen_order() {
    let hits = search(LINES, "美羽", "早上好", Language::SimplifiedChinese).unwrap();
    let indices = parse_selection("4, 2", hits.len()).unwrap();
    let positions = select_positions(&hits, &indices).unwrap();
    assert_eq!(positions.len(), 2);
    assert_eq!(positions[0].storage, "d.ks");
    assert_eq!(positions[0].label, "*end");
    assert_eq!(positions[0].text_index.get(), 4);
    assert_eq!(positions[1].storage, "b.ks");
    assert_eq!(positions[1].text_index.get(), 1);
    assert!(select_positions(&hits, &[99]).is_err());
}

#[test]
fn generates_continuous_playlist_and_utf16le_encoding() {
    let positions = vec![
        Position {
            storage: "x_★本編－その２（覚醒）.ks".into(),
            label: "*dummy1".into(),
            text_index: NonZeroU32::new(8).unwrap(),
        },
        Position {
            storage: "x_美羽－その４（初体験）.ks".into(),
            label: "*dummy1".into(),
            text_index: NonZeroU32::new(3).unwrap(),
        },
    ];
    let ks = generate_playlist_ks(&positions);
    assert!(ks.contains("*entry\r\n[eval exp=\"gcInitPlayback()\"]\r\n"));
    assert!(ks.contains("[syscover visible=false]\r\n"));
    assert!(ks.contains("[store enabled=true]\r\n"));
    assert!(ks.contains("[historyopt uiload]\r\n"));
    assert!(ks.contains("[sysinit]\r\n"));
    assert!(ks.contains("[quickmenu fadein]\r\n"));
    assert!(ks.contains("[sysupdate]\r\n"));
    assert!(ks.contains("[eval exp=\"gcPrepareWindowForSession()\"]\r\n"));
    assert!(ks.contains("[eval exp=\"gcApplyDisplayTarget()\"]\r\n"));
    assert!(ks.contains("[eval exp=\"gcWaitRecorderReady()\"]\r\n"));
    assert!(ks.contains("*item_0\r\n[eval exp=\"gcPrepareItem(0)\"]\r\n"));
    assert!(ks.contains("[wait time=&tf.gcFadeWait cond=\"tf.gcFadeWait > 0\" canskip=false]\r\n"));
    assert!(ks.contains("*item_1\r\n[eval exp=\"gcPrepareItem(1)\"]\r\n"));
    assert!(ks.contains("[eval exp=\"gcSeekItem(1)\"]\r\n"));
    assert!(ks.contains("[eval exp=\"gcRestoreMode()\"]\r\n[sceneplay]\r\n"));
    assert!(ks.contains("*done\r\n[eval exp=\"gcFinishPlayback()\"]\r\n[s]\r\n"));

    let tsv = encode_playlist_tsv(&positions);
    assert_eq!(
        tsv,
        "x_★本編－その２（覚醒）.ks\t*dummy1\t8\r\nx_美羽－その４（初体験）.ks\t*dummy1\t3\r\n"
    );
    assert_eq!(
        encode_transition_tsv(TransitionConfig::new(TransitionKind::Wipe, Some(500)).unwrap()),
        "wipe\t500\r\n"
    );
    assert_eq!(
        encode_display_tsv(DisplayTarget::Default),
        "default\t0\t0\r\n"
    );
    assert_eq!(
        encode_display_tsv(DisplayTarget::BorderlessFullscreen),
        "fullscreen\t0\t0\r\n"
    );
    assert_eq!(
        encode_display_tsv(DisplayTarget::size(1920, 1080).unwrap()),
        "size\t1920\t1080\r\n"
    );
    assert_eq!(
        encode_subtitle_tsv(SubtitleConfig::new(
            Language::SimplifiedChinese,
            false,
            Language::Japanese
        )),
        "2\t-1\r\n"
    );
    assert_eq!(
        encode_subtitle_tsv(SubtitleConfig::new(
            Language::SimplifiedChinese,
            true,
            Language::Japanese
        )),
        "2\t0\r\n"
    );
    assert_eq!(
        encode_subtitle_tsv(SubtitleConfig::new(
            Language::Japanese,
            true,
            Language::Japanese
        )),
        "0\t-1\r\n"
    );

    let playlist_items = vec![
        PlaybackItem {
            position: positions[0].clone(),
            speaker: "梓".into(),
            text: "cn".into(),
            language: None,
        },
        PlaybackItem {
            position: positions[1].clone(),
            speaker: "美羽".into(),
            text: "en".into(),
            language: Some(Language::English),
        },
    ];
    let mut bilingual_opts = GameOptionValues::new();
    bilingual_opts.insert(OPT_PLAY_LANGUAGE.into(), "auto".into());
    bilingual_opts.insert(OPT_BILINGUAL.into(), "true".into());
    bilingual_opts.insert(OPT_SUB_LANGUAGE.into(), "ja".into());
    assert_eq!(
        encode_playlist_items_tsv(
            &playlist_items,
            Language::SimplifiedChinese,
            &bilingual_opts
        ),
        "x_★本編－その２（覚醒）.ks\t*dummy1\t8\t2\t0\r\nx_美羽－その４（初体験）.ks\t*dummy1\t3\t1\t0\r\n"
    );

    let mut fixed_cn = GameOptionValues::new();
    fixed_cn.insert(OPT_PLAY_LANGUAGE.into(), "zh-CN".into());
    fixed_cn.insert(OPT_BILINGUAL.into(), "false".into());
    assert_eq!(
        encode_playlist_items_tsv(&playlist_items, Language::English, &fixed_cn),
        "x_★本編－その２（覚醒）.ks\t*dummy1\t8\t2\t-1\r\nx_美羽－その４（初体験）.ks\t*dummy1\t3\t2\t-1\r\n"
    );

    assert_eq!(
        "auto".parse::<PlaybackLanguage>().unwrap(),
        PlaybackLanguage::Auto
    );
    assert_eq!(
        "zh-CN".parse::<PlaybackLanguage>().unwrap(),
        PlaybackLanguage::Fixed(Language::SimplifiedChinese)
    );
    assert_eq!(
        PlaybackLanguage::Auto.resolve(Language::SimplifiedChinese),
        Language::SimplifiedChinese
    );
    assert_eq!(
        PlaybackLanguage::Fixed(Language::Japanese).resolve(Language::SimplifiedChinese),
        Language::Japanese
    );
    assert!("invalid".parse::<PlaybackLanguage>().is_err());
    assert_eq!(
        encode_runtime_tsv(RuntimeTuning {
            startup_timeout_secs: 90,
            recorder_ready_timeout_ms: 15_000,
            window_settle_ms: 300,
            heartbeat_interval_ms: 33,
        }),
        "15000\t33\t300\r\n"
    );

    let encoded = encode_utf16le_bom(&tsv);
    assert_eq!(&encoded[..2], &[0xFF, 0xFE]);
    let words: Vec<u16> = encoded[2..]
        .chunks_exact(2)
        .map(|c| u16::from_le_bytes([c[0], c[1]]))
        .collect();
    assert_eq!(String::from_utf16(&words).unwrap(), tsv);
}

#[test]
fn validates_game_registered_options_and_dracuriot_subtitle_resolution() {
    let mut vals = GameOptionValues::new();
    let sub_spec = DRACURIOT_OPTIONS
        .iter()
        .find(|s| s.key == OPT_SUB_LANGUAGE)
        .unwrap();
    // Hidden while bilingual != true.
    assert!(!option_is_visible(sub_spec, &vals));

    vals.insert(OPT_BILINGUAL.into(), "true".into());
    assert!(option_is_visible(sub_spec, &vals));

    vals.insert(OPT_PLAY_LANGUAGE.into(), "auto".into());
    vals.insert(OPT_SUB_LANGUAGE.into(), "ja".into());
    assert!(validate_option_values(DRACURIOT_OPTIONS, &vals).is_ok());

    assert_eq!(
        resolve_subtitle(&vals, Language::SimplifiedChinese),
        SubtitleConfig::new(Language::SimplifiedChinese, true, Language::Japanese)
    );
    assert_eq!(
        resolve_subtitle(&vals, Language::Japanese),
        SubtitleConfig::new(Language::Japanese, true, Language::Japanese)
    );

    let mut unknown_key = GameOptionValues::new();
    unknown_key.insert("unknown_opt".into(), "1".into());
    assert!(
        validate_option_values(DRACURIOT_OPTIONS, &unknown_key)
            .unwrap_err()
            .contains("未知游戏选项")
    );

    let mut bad_choice = GameOptionValues::new();
    bad_choice.insert(OPT_PLAY_LANGUAGE.into(), "fr".into());
    assert!(
        validate_option_values(DRACURIOT_OPTIONS, &bad_choice)
            .unwrap_err()
            .contains("值无效")
    );

    let mut bad_bool = GameOptionValues::new();
    bad_bool.insert(OPT_BILINGUAL.into(), "maybe".into());
    assert!(
        validate_option_values(DRACURIOT_OPTIONS, &bad_bool)
            .unwrap_err()
            .contains("仅支持 true 或 false")
    );
}

#[test]
fn resolves_explicit_game_dir_and_prefers_64bit() {
    let dir = unique_temp_dir("galc-game-test");
    fs::create_dir_all(&dir).unwrap();

    // Missing data.xp3 fails.
    assert!(resolve_game_executable(Some(&dir)).is_err());

    fs::write(dir.join("data.xp3"), b"").unwrap();
    fs::write(dir.join("dracuriot.exe"), b"").unwrap();
    assert_eq!(
        resolve_game_executable(Some(&dir)).unwrap(),
        std::path::absolute(dir.join("dracuriot.exe")).unwrap()
    );

    fs::write(dir.join("dracuriot64.exe"), b"").unwrap();
    assert_eq!(
        resolve_game_executable(Some(&dir)).unwrap(),
        std::path::absolute(dir.join("dracuriot64.exe")).unwrap()
    );

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn catalog_writer_round_trips_and_cleans_up_aborted_temp() {
    let dir = unique_temp_dir("galc-catalog-test");
    fs::create_dir_all(&dir).unwrap();
    let out = dir.join("dialogue.tsv");

    // Dropped without finish() leaves no output or temp file.
    {
        let mut writer = CatalogWriter::create(&out).unwrap();
        writer
            .write_entry(&CatalogEntry {
                position: Position {
                    storage: "scene1.ks".into(),
                    label: "*l1".into(),
                    text_index: NonZeroU32::new(1).unwrap(),
                },
                canonical_speaker: "Hero",
                translations: [("Hero", "hi"); 4],
            })
            .unwrap();
        assert_eq!(writer.count(), 1);
    }
    assert!(!out.exists());
    assert_eq!(fs::read_dir(&dir).unwrap().count(), 0);

    // Finished writer sanitizes control characters and is searchable.
    let mut writer = CatalogWriter::create(&out).unwrap();
    writer
        .write_entry(&CatalogEntry {
            position: Position {
                storage: "ch01.ks".into(),
                label: "*start".into(),
                text_index: NonZeroU32::new(42).unwrap(),
            },
            canonical_speaker: "美羽",
            translations: [
                ("美羽", "「おはよう\\n佑斗」"),
                ("Miu", "Good\tmorning\r\nYuto"),
                ("美羽", "早上好\n佑斗"),
                ("美羽", "早安"),
            ],
        })
        .unwrap();
    assert_eq!(writer.finish().unwrap(), 1);

    let catalog = fs::read_to_string(&out).unwrap();
    let hits = search(&catalog, "Miu", "morning Yuto", Language::English).unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].position.to_string(), "ch01.ks *start #42");
    assert_eq!(hits[0].text, "Good morning Yuto");

    let cn_hits = search(&catalog, "美羽", "早上好 佑斗", Language::SimplifiedChinese).unwrap();
    assert_eq!(cn_hits.len(), 1);

    let _ = fs::remove_dir_all(&dir);
}

struct MockConfig {
    id: &'static str,
    aliases: &'static [&'static str],
    marker_file: &'static str,
    fail_session: bool,
}

struct MockAdapter {
    cfg: MockConfig,
    last_run_dir: Arc<Mutex<Option<PathBuf>>>,
    last_plan: Arc<Mutex<Option<PlaybackPlan>>>,
}

static MOCK_OPTIONS: &[GameOptionSpec] = &[GameOptionSpec {
    key: "flag",
    label: "mock flag",
    description: "mock option",
    kind: GameOptionKind::Bool { default: false },
    show_in_toolbar: false,
    visible_when: None,
}];

impl GameAdapter for MockAdapter {
    fn descriptor(&self) -> GameDescriptor {
        GameDescriptor {
            id: self.cfg.id,
            display_name: self.cfg.id,
            engine: "MockEngine",
            catalog_namespace: self.cfg.id,
            aliases: self.cfg.aliases,
        }
    }

    fn runtime_options(&self) -> &'static [GameOptionSpec] {
        MOCK_OPTIONS
    }

    fn resolve_executable(&self, explicit: Option<&Path>) -> Result<PathBuf, Box<dyn Error>> {
        let dir = explicit.ok_or("missing path")?;
        if dir.join(self.cfg.marker_file).is_file() {
            Ok(dir.join("game.exe"))
        } else {
            Err("marker not found".into())
        }
    }

    fn index_scripts(
        &self,
        _source_dir: &Path,
        writer: &mut CatalogWriter,
    ) -> Result<IndexSummary, Box<dyn Error>> {
        writer.write_entry(&CatalogEntry {
            position: Position {
                storage: "mock.txt".into(),
                label: String::new(),
                text_index: NonZeroU32::new(7).unwrap(),
            },
            canonical_speaker: "Alice",
            translations: [
                ("Alice", "Hello"),
                ("Alice", "Hello"),
                ("爱丽丝", "你好"),
                ("愛麗絲", "你好"),
            ],
        })?;
        Ok(IndexSummary {
            scripts: 1,
            lines: 1,
        })
    }

    fn launch_playback(
        &self,
        plan: &PlaybackPlan,
        run_dir: &Path,
    ) -> Result<Box<dyn PlaybackSession>, Box<dyn Error>> {
        *self.last_run_dir.lock().unwrap() = Some(run_dir.to_path_buf());
        *self.last_plan.lock().unwrap() = Some(plan.clone());
        fs::write(run_dir.join("marker.txt"), b"ok")?;
        Ok(Box::new(MockSession {
            items: plan.items.clone(),
            fail: self.cfg.fail_session,
        }))
    }
}

struct MockSession {
    items: Vec<PlaybackItem>,
    fail: bool,
}

impl PlaybackSession for MockSession {
    fn run(
        self: Box<Self>,
        observer: &mut dyn PlaybackObserver,
    ) -> Result<PlaybackOutcome, Box<dyn Error>> {
        observer.on_event(&PlaybackEvent::SessionStarted { pid: Some(1234) })?;
        for (index, item) in self.items.iter().enumerate() {
            observer.on_event(&PlaybackEvent::LineStarted {
                index,
                position: item.position.clone(),
                game_tick_ms: Some(100),
            })?;
            if self.fail {
                return Err("mock playback error".into());
            }
            observer.on_event(&PlaybackEvent::LineFinished {
                index,
                game_tick_ms: Some(500),
            })?;
        }
        observer.on_event(&PlaybackEvent::Completed)?;
        Ok(PlaybackOutcome::Completed)
    }
}

#[derive(Default)]
struct RecordingObserver {
    events: Vec<PlaybackEvent>,
    fail_on_line_started: bool,
}

impl PlaybackObserver for RecordingObserver {
    fn on_event(&mut self, event: &PlaybackEvent) -> Result<(), Box<dyn Error>> {
        if self.fail_on_line_started && matches!(event, PlaybackEvent::LineStarted { .. }) {
            return Err("observer aborted".into());
        }
        self.events.push(event.clone());
        Ok(())
    }
}

#[test]
fn registry_resolves_by_id_alias_game_path_and_skips_planned_on_auto_select() {
    let dir = unique_temp_dir("galc-registry-test");
    let game_a = dir.join("game-a");
    let game_b = dir.join("game-b");
    fs::create_dir_all(&game_a).unwrap();
    fs::create_dir_all(&game_b).unwrap();
    fs::write(game_a.join("alpha.pak"), b"").unwrap();
    fs::write(game_b.join("beta.pak"), b"").unwrap();

    let mut registry = GameRegistry::new();
    assert!(registry.resolve(None, None).is_err());

    registry.register(Box::new(MockAdapter {
        cfg: MockConfig {
            id: "alpha",
            aliases: &["a-game"],
            marker_file: "alpha.pak",
            fail_session: false,
        },
        last_run_dir: Arc::default(),
        last_plan: Arc::default(),
    }));
    // Adding a Planned placeholder adapter must keep auto-selection unambiguous on the single Ready adapter.
    registry.register(Box::new(OtherGameAdapter));
    assert_eq!(registry.resolve(None, None).unwrap().descriptor().id, "alpha");
    assert_eq!(
        registry.resolve(Some("other"), None).unwrap().descriptor().id,
        "other"
    );

    registry.register(Box::new(MockAdapter {
        cfg: MockConfig {
            id: "beta",
            aliases: &["b-game"],
            marker_file: "beta.pak",
            fail_session: false,
        },
        last_run_dir: Arc::default(),
        last_plan: Arc::default(),
    }));

    // Multiple Ready adapters require explicit --adapter or matching game path.
    assert!(registry.resolve(None, None).is_err());
    assert_eq!(
        registry.resolve(Some("B-GAME"), None).unwrap().descriptor().id,
        "beta"
    );
    assert_eq!(
        registry.resolve(None, Some(&game_a)).unwrap().descriptor().id,
        "alpha"
    );
    assert_eq!(
        registry.resolve(None, Some(&game_b)).unwrap().descriptor().id,
        "beta"
    );
    assert!(registry.resolve(Some("unknown"), None).is_err());

    // Default registry includes Ready dracuriot + Planned other, and auto-resolves to dracuriot.
    let defaults = default_registry();
    assert_eq!(defaults.resolve(None, None).unwrap().descriptor().id, "dracuriot");
    assert!(matches!(
        defaults.find("other").unwrap().capabilities().status,
        AdapterStatus::Planned { .. }
    ));

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn workflow_orchestrates_indexing_events_planned_rejection_and_workspace_lifecycle() {
    let dir = unique_temp_dir("galc-workflow-test");
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("mock.pak"), b"").unwrap();

    // Planned adapter is rejected cleanly before creating temp dirs or output files.
    let planned_catalog = dir.join("planned.tsv");
    let err = workflow::index_game(&OtherGameAdapter, &dir, &planned_catalog).unwrap_err();
    assert!(err.to_string().contains("暂未接入"));
    assert!(!planned_catalog.exists());

    let err = workflow::play_items(
        &OtherGameAdapter,
        Some(&dir),
        vec![PlaybackItem {
            position: Position {
                storage: "a".into(),
                label: "".into(),
                text_index: NonZeroU32::new(1).unwrap(),
            },
            speaker: "s".into(),
            text: "t".into(),
            language: None,
        }],
        PlaybackOptions::default(),
        &mut RecordingObserver::default(),
    )
    .unwrap_err();
    assert!(err.to_string().contains("暂未接入"));

    let last_run_dir = Arc::new(Mutex::new(None));
    let last_plan = Arc::new(Mutex::new(None));
    let adapter = MockAdapter {
        cfg: MockConfig {
            id: "mock",
            aliases: &[],
            marker_file: "mock.pak",
            fail_session: false,
        },
        last_run_dir: Arc::clone(&last_run_dir),
        last_plan: Arc::clone(&last_plan),
    };

    let catalog_path = dir.join("dialogue.tsv");
    let summary = workflow::index_game(&adapter, &dir, &catalog_path).unwrap();
    assert_eq!(
        summary,
        IndexSummary {
            scripts: 1,
            lines: 1
        }
    );
    let catalog = workflow::load_catalog(&catalog_path).unwrap();
    let hits = search(&catalog, "爱丽丝", "你好", Language::SimplifiedChinese).unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!(adapter.format_position(&hits[0].position), "mock.txt #7");

    let items = vec![PlaybackItem {
        position: hits[0].position.clone(),
        speaker: hits[0].speaker.to_owned(),
        text: hits[0].text.to_owned(),
        language: Some(Language::SimplifiedChinese),
    }];
    let custom_transition = TransitionConfig::new(TransitionKind::Fade, Some(650)).unwrap();
    let rec_hint = Some(RecordingHint {
        post_line_wait_ms: 450,
    });
    let custom_display = DisplayTarget::size(1920, 1080).unwrap();
    let mut custom_opts = GameOptionValues::new();
    custom_opts.insert("flag".into(), "true".into());
    let custom_runtime = RuntimeTuning {
        startup_timeout_secs: 45,
        recorder_ready_timeout_ms: 15_000,
        window_settle_ms: 300,
        heartbeat_interval_ms: 25,
    };
    let mut observer = RecordingObserver::default();
    let outcome = workflow::play_items(
        &adapter,
        Some(&dir),
        items.clone(),
        PlaybackOptions {
            mode: PlaybackMode::Automated,
            transition: custom_transition,
            display: custom_display,
            fallback_language: Language::SimplifiedChinese,
            game_options: custom_opts.clone(),
            recording: rec_hint,
            runtime: custom_runtime,
        },
        &mut observer,
    )
    .unwrap();
    assert_eq!(outcome, PlaybackOutcome::Completed);
    let recorded_plan = last_plan.lock().unwrap().clone().unwrap();
    assert_eq!(recorded_plan.mode, PlaybackMode::Automated);
    assert_eq!(recorded_plan.transition, custom_transition);
    assert_eq!(recorded_plan.display, custom_display);
    assert_eq!(recorded_plan.fallback_language, Language::SimplifiedChinese);
    assert_eq!(recorded_plan.game_options, custom_opts);
    assert_eq!(recorded_plan.recording, rec_hint);
    assert_eq!(recorded_plan.runtime, custom_runtime);
    assert_eq!(
        observer.events,
        vec![
            PlaybackEvent::SessionStarted { pid: Some(1234) },
            PlaybackEvent::LineStarted {
                index: 0,
                position: hits[0].position.clone(),
                game_tick_ms: Some(100),
            },
            PlaybackEvent::LineFinished {
                index: 0,
                game_tick_ms: Some(500),
            },
            PlaybackEvent::Completed,
        ]
    );
    // Run workspace is cleaned up on success.
    let success_run_dir = last_run_dir.lock().unwrap().clone().unwrap();
    assert!(!success_run_dir.exists());

    // Observer failure aborts playback and preserves workspace for diagnostics.
    let mut failing_observer = RecordingObserver {
        events: Vec::new(),
        fail_on_line_started: true,
    };
    let err = workflow::play_items(
        &adapter,
        Some(&dir),
        items.clone(),
        PlaybackOptions::default(),
        &mut failing_observer,
    )
    .unwrap_err();
    assert!(err.to_string().contains("observer aborted"));
    let failed_run_dir = last_run_dir.lock().unwrap().clone().unwrap();
    assert!(failed_run_dir.exists());
    let _ = fs::remove_dir_all(&failed_run_dir);

    // Session failure preserves workspace too.
    let failing_adapter = MockAdapter {
        cfg: MockConfig {
            id: "mock",
            aliases: &[],
            marker_file: "mock.pak",
            fail_session: true,
        },
        last_run_dir: Arc::clone(&last_run_dir),
        last_plan: Arc::default(),
    };
    let err = workflow::play_items(
        &failing_adapter,
        Some(&dir),
        items,
        PlaybackOptions::default(),
        &mut RecordingObserver::default(),
    )
    .unwrap_err();
    assert!(err.to_string().contains("mock playback error"));
    let err_run_dir = last_run_dir.lock().unwrap().clone().unwrap();
    assert!(err_run_dir.exists());
    let _ = fs::remove_dir_all(&err_run_dir);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn parses_transition_kinds_and_validates_durations() {
    assert_eq!(
        "crossfade".parse::<TransitionKind>().unwrap(),
        TransitionKind::Crossfade
    );
    assert_eq!(
        "XFADE".parse::<TransitionKind>().unwrap(),
        TransitionKind::Crossfade
    );
    assert_eq!(
        "fade".parse::<TransitionKind>().unwrap(),
        TransitionKind::Fade
    );
    assert_eq!(
        "wipe".parse::<TransitionKind>().unwrap(),
        TransitionKind::Wipe
    );
    assert_eq!(
        "none".parse::<TransitionKind>().unwrap(),
        TransitionKind::None
    );
    assert!("dissolve".parse::<TransitionKind>().is_err());

    assert_eq!(
        TransitionConfig::default(),
        TransitionConfig {
            kind: TransitionKind::Crossfade,
            duration_ms: TransitionConfig::DEFAULT_DURATION_MS,
        }
    );
    assert_eq!(
        TransitionConfig::new(TransitionKind::None, None).unwrap(),
        TransitionConfig {
            kind: TransitionKind::None,
            duration_ms: 0,
        }
    );
    assert_eq!(
        TransitionConfig::new(TransitionKind::Wipe, None).unwrap(),
        TransitionConfig {
            kind: TransitionKind::Wipe,
            duration_ms: TransitionConfig::DEFAULT_DURATION_MS,
        }
    );
    assert!(TransitionConfig::new(TransitionKind::Crossfade, Some(10_001)).is_err());
}

#[test]
fn galc_cli_documents_games_and_validates_options() {
    let bin = env!("CARGO_BIN_EXE_galc");
    let dir = unique_temp_dir("galc-cli-config-test");
    let cfg_path = dir.join("config.toml");

    let help = Command::new(bin)
        .env("GALC_CONFIG", &cfg_path)
        .arg("--help")
        .output()
        .unwrap();
    assert!(help.status.success());
    let help_text = String::from_utf8_lossy(&help.stdout);
    assert!(help_text.contains("galc games"));
    assert!(help_text.contains("--game-opt"));
    assert!(help_text.contains("--auto"));
    assert!(help_text.contains("--transition"));
    assert!(help_text.contains("--transition-ms"));
    assert!(help_text.contains("--size"));
    assert!(help_text.contains("--fullscreen"));
    assert!(help_text.contains("--config"));
    assert!(help_text.contains("--regex"));
    assert!(help_text.contains("-E"));
    assert!(help_text.contains("--play-lang"));
    assert!(help_text.contains("--bilingual"));
    assert!(help_text.contains("--sub-lang"));
    assert!(help_text.contains("galc config"));

    let games_out = Command::new(bin)
        .env("GALC_CONFIG", &cfg_path)
        .arg("games")
        .output()
        .unwrap();
    assert!(games_out.status.success());
    let games_text = String::from_utf8_lossy(&games_out.stdout);
    assert!(games_text.contains("dracuriot"));
    assert!(games_text.contains("[就绪]"));
    assert!(games_text.contains("play_language"));
    assert!(games_text.contains("other"));
    assert!(games_text.contains("[TODO]"));

    let bilingual_conflict = Command::new(bin)
        .env("GALC_CONFIG", &cfg_path)
        .args(["search", "美羽", "早上好", "--bilingual", "--no-bilingual"])
        .output()
        .unwrap();
    assert!(!bilingual_conflict.status.success());
    assert!(
        String::from_utf8_lossy(&bilingual_conflict.stderr)
            .contains("--bilingual 不能与 --no-bilingual 同时使用")
    );

    let sub_conflict = Command::new(bin)
        .env("GALC_CONFIG", &cfg_path)
        .args(["search", "美羽", "早上好", "--no-bilingual", "--sub-lang", "ja"])
        .output()
        .unwrap();
    assert!(!sub_conflict.status.success());
    assert!(
        String::from_utf8_lossy(&sub_conflict.stderr)
            .contains("--no-bilingual 不能与 --sub-lang 同时使用")
    );

    let no_play_lang_conflict = Command::new(bin)
        .env("GALC_CONFIG", &cfg_path)
        .args(["search", "美羽", "早上好", "--no-play", "--play-lang", "zh-CN"])
        .output()
        .unwrap();
    assert!(!no_play_lang_conflict.status.success());
    assert!(
        String::from_utf8_lossy(&no_play_lang_conflict.stderr)
            .contains("--no-play 不能与播放或游戏运行时选项参数同时使用")
    );

    let no_play_game_opt_conflict = Command::new(bin)
        .env("GALC_CONFIG", &cfg_path)
        .args([
            "search",
            "美羽",
            "早上好",
            "--no-play",
            "--game-opt",
            "bilingual=true",
        ])
        .output()
        .unwrap();
    assert!(!no_play_game_opt_conflict.status.success());
    assert!(
        String::from_utf8_lossy(&no_play_game_opt_conflict.stderr)
            .contains("--no-play 不能与播放或游戏运行时选项参数同时使用")
    );

    let bad_game_opt = Command::new(bin)
        .env("GALC_CONFIG", &cfg_path)
        .args([
            "search",
            "美羽",
            "早上好",
            "--game-opt",
            "missing_eq",
        ])
        .output()
        .unwrap();
    assert!(!bad_game_opt.status.success());
    assert!(String::from_utf8_lossy(&bad_game_opt.stderr).contains("格式无效"));

    let regex_conflict = Command::new(bin)
        .env("GALC_CONFIG", &cfg_path)
        .args(["search", "美羽", "早上好", "--regex", "--no-regex"])
        .output()
        .unwrap();
    assert!(!regex_conflict.status.success());
    assert!(
        String::from_utf8_lossy(&regex_conflict.stderr).contains("--regex 不能与 --no-regex 同时使用")
    );

    let catalog_path = dir.join("dialogue.tsv");
    fs::create_dir_all(&dir).unwrap();
    fs::write(&catalog_path, LINES).unwrap();

    // Planned adapter returns an explicit TODO error even if catalog exists.
    let planned_err = Command::new(bin)
        .env("GALC_CONFIG", &cfg_path)
        .env("GALC_CATALOG", &catalog_path)
        .args(["search", "-a", "other", "早上好", "--no-play"])
        .output()
        .unwrap();
    assert!(!planned_err.status.success());
    assert!(String::from_utf8_lossy(&planned_err.stderr).contains("尚未接入"));

    // Unknown --game-opt key fails validation against adapter's registered options.
    let unknown_opt = Command::new(bin)
        .env("GALC_CONFIG", &cfg_path)
        .env("GALC_CATALOG", &catalog_path)
        .args([
            "search",
            "美羽",
            "早上好",
            "--game-opt",
            "nonexistent=1",
            "-s",
            "1",
        ])
        .output()
        .unwrap();
    assert!(!unknown_opt.status.success());
    assert!(String::from_utf8_lossy(&unknown_opt.stderr).contains("未知游戏选项"));

    let regex_cn = Command::new(bin)
        .env("GALC_CONFIG", &cfg_path)
        .env("GALC_CATALOG", &catalog_path)
        .args(["search", "美羽", "早上好2|早上好4", "-l", "zh-CN", "-E", "--no-play"])
        .output()
        .unwrap();
    assert!(regex_cn.status.success());
    let regex_cn_out = String::from_utf8_lossy(&regex_cn.stdout);
    assert_eq!(regex_cn_out.lines().count(), 2);
    assert!(regex_cn_out.contains("早上好2"));
    assert!(regex_cn_out.contains("早上好4"));

    let regex_cross = Command::new(bin)
        .env("GALC_CONFIG", &cfg_path)
        .env("GALC_CATALOG", &catalog_path)
        .args(["search", "美羽", "おはよう", "-l", "zh-CN", "-E", "--no-play"])
        .output()
        .unwrap();
    assert!(regex_cross.status.success());
    assert!(String::from_utf8_lossy(&regex_cross.stdout).trim().is_empty());

    let regex_bad = Command::new(bin)
        .env("GALC_CONFIG", &cfg_path)
        .env("GALC_CATALOG", &catalog_path)
        .args(["search", "美羽", "[unclosed", "-E", "--no-play"])
        .output()
        .unwrap();
    assert!(!regex_bad.status.success());
    assert!(String::from_utf8_lossy(&regex_bad.stderr).contains("无效的正则表达式"));

    // Omitting speaker or passing "" searches across all speakers.
    let one_arg_all = Command::new(bin)
        .env("GALC_CONFIG", &cfg_path)
        .env("GALC_CATALOG", &catalog_path)
        .args(["search", "早上好", "-l", "zh-CN", "--no-play"])
        .output()
        .unwrap();
    assert!(one_arg_all.status.success());
    assert_eq!(String::from_utf8_lossy(&one_arg_all.stdout).lines().count(), 4);

    let empty_speaker = Command::new(bin)
        .env("GALC_CONFIG", &cfg_path)
        .env("GALC_CATALOG", &catalog_path)
        .args(["search", "", "早上好", "-l", "zh-CN", "--no-play"])
        .output()
        .unwrap();
    assert!(empty_speaker.status.success());
    assert_eq!(
        String::from_utf8_lossy(&empty_speaker.stdout).lines().count(),
        4
    );

    let auto_conflict = Command::new(bin)
        .env("GALC_CONFIG", &cfg_path)
        .args(["search", "美羽", "早上好", "--no-play", "--auto"])
        .output()
        .unwrap();
    assert!(!auto_conflict.status.success());
    assert!(
        String::from_utf8_lossy(&auto_conflict.stderr).contains("--no-play 不能与 --auto 同时使用")
    );

    let trans_conflict = Command::new(bin)
        .env("GALC_CONFIG", &cfg_path)
        .args([
            "search",
            "美羽",
            "早上好",
            "--no-play",
            "--transition",
            "fade",
        ])
        .output()
        .unwrap();
    assert!(!trans_conflict.status.success());
    assert!(
        String::from_utf8_lossy(&trans_conflict.stderr)
            .contains("--no-play 不能与转场参数同时使用")
    );

    let bad_kind = Command::new(bin)
        .env("GALC_CONFIG", &cfg_path)
        .args(["search", "美羽", "早上好", "--transition", "unknown"])
        .output()
        .unwrap();
    assert!(!bad_kind.status.success());
    assert!(String::from_utf8_lossy(&bad_kind.stderr).contains("未知转场效果"));

    let bad_ms = Command::new(bin)
        .env("GALC_CONFIG", &cfg_path)
        .args(["search", "美羽", "早上好", "--transition-ms", "15000"])
        .output()
        .unwrap();
    assert!(!bad_ms.status.success());
    assert!(String::from_utf8_lossy(&bad_ms.stderr).contains("转场耗时不能超过"));

    assert!(help_text.contains("--record"));
    assert!(help_text.contains("--fps"));
    assert!(help_text.contains("--post-wait"));

    let rec_conflict = Command::new(bin)
        .env("GALC_CONFIG", &cfg_path)
        .args(["search", "美羽", "早上好", "--no-play", "--record", "out"])
        .output()
        .unwrap();
    assert!(!rec_conflict.status.success());
    assert!(
        String::from_utf8_lossy(&rec_conflict.stderr).contains("--no-play 不能与录制参数同时使用")
    );

    let fps_without_rec = Command::new(bin)
        .env("GALC_CONFIG", &cfg_path)
        .args(["search", "美羽", "早上好", "--fps", "30"])
        .output()
        .unwrap();
    assert!(!fps_without_rec.status.success());
    assert!(
        String::from_utf8_lossy(&fps_without_rec.stderr).contains("仅在指定 --record 时有效")
    );

    let bad_fps = Command::new(bin)
        .env("GALC_CONFIG", &cfg_path)
        .args(["search", "美羽", "早上好", "--record", "out", "--fps", "120"])
        .output()
        .unwrap();
    assert!(!bad_fps.status.success());
    assert!(String::from_utf8_lossy(&bad_fps.stderr).contains("帧率超出范围"));

    let size_conflict = Command::new(bin)
        .env("GALC_CONFIG", &cfg_path)
        .args(["search", "美羽", "早上好", "--size", "1080p", "--fullscreen"])
        .output()
        .unwrap();
    assert!(!size_conflict.status.success());
    assert!(
        String::from_utf8_lossy(&size_conflict.stderr).contains("--fullscreen 不能与 --size 同时使用")
    );

    let size_no_play = Command::new(bin)
        .env("GALC_CONFIG", &cfg_path)
        .args(["search", "美羽", "早上好", "--no-play", "--size", "1080p"])
        .output()
        .unwrap();
    assert!(!size_no_play.status.success());
    assert!(
        String::from_utf8_lossy(&size_no_play.stderr)
            .contains("--no-play 不能与窗口尺寸参数同时使用")
    );

    let bad_size = Command::new(bin)
        .env("GALC_CONFIG", &cfg_path)
        .args(["search", "美羽", "早上好", "--size", "1921x1080"])
        .output()
        .unwrap();
    assert!(!bad_size.status.success());
    assert!(String::from_utf8_lossy(&bad_size.stderr).contains("必须为偶数"));

    // Config subcommands with isolated GALC_CONFIG.
    let path_out = Command::new(bin)
        .env("GALC_CONFIG", &cfg_path)
        .args(["config", "path"])
        .output()
        .unwrap();
    assert!(path_out.status.success());
    assert_eq!(
        String::from_utf8_lossy(&path_out.stdout).trim(),
        cfg_path.display().to_string()
    );

    let init_out = Command::new(bin)
        .env("GALC_CONFIG", &cfg_path)
        .args(["config", "init"])
        .output()
        .unwrap();
    assert!(init_out.status.success());
    assert!(cfg_path.is_file());

    let init_dup = Command::new(bin)
        .env("GALC_CONFIG", &cfg_path)
        .args(["config", "init"])
        .output()
        .unwrap();
    assert!(!init_dup.status.success());
    assert!(String::from_utf8_lossy(&init_dup.stderr).contains("--force"));

    let show_out = Command::new(bin)
        .args(["config", "show", "--config"])
        .arg(&cfg_path)
        .output()
        .unwrap();
    assert!(show_out.status.success());
    let show_text = String::from_utf8_lossy(&show_out.stdout);
    assert!(show_text.contains("已存在"));
    assert!(show_text.contains("[recording]"));
    assert!(show_text.contains("实际使用的 ffmpeg"));

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn parses_dracuriot_runtime_event_lines() {
    let items = vec![PlaybackItem {
        position: Position {
            storage: "a.ks".into(),
            label: "*dummy1".into(),
            text_index: NonZeroU32::new(8).unwrap(),
        },
        speaker: "美羽".into(),
        text: "「早上好」".into(),
        language: None,
    }];

    assert_eq!(
        parse_runtime_event("entered", Some(99), &items).unwrap(),
        Some(PlaybackEvent::SessionStarted { pid: Some(99) })
    );
    assert_eq!(
        parse_runtime_event("window-ready tick=12345", Some(99), &items).unwrap(),
        Some(PlaybackEvent::WindowReady {
            pid: Some(99),
            game_tick_ms: Some(12345),
        })
    );
    assert_eq!(
        parse_runtime_event("record-ack tick=12400", Some(99), &items).unwrap(),
        Some(PlaybackEvent::RecorderSynced {
            game_tick_ms: 12400,
        })
    );
    assert_eq!(
        parse_runtime_event("playback-init count=1", Some(99), &items).unwrap(),
        None
    );
    assert_eq!(
        parse_runtime_event(
            "playing=0 storage=a.ks label=*dummy1 textId=8 line=50 tick=12500",
            Some(99),
            &items
        )
        .unwrap(),
        Some(PlaybackEvent::LineStarted {
            index: 0,
            position: items[0].position.clone(),
            game_tick_ms: Some(12500),
        })
    );
    assert_eq!(
        parse_runtime_event("line-ready=0 tick=12625", Some(99), &items).unwrap(),
        Some(PlaybackEvent::LineReady {
            index: 0,
            game_tick_ms: Some(12625),
        })
    );
    assert_eq!(
        parse_runtime_event("finished=0 tick=14800", Some(99), &items).unwrap(),
        Some(PlaybackEvent::LineFinished {
            index: 0,
            game_tick_ms: Some(14800),
        })
    );
    assert_eq!(
        parse_runtime_event("playback-completed", Some(99), &items).unwrap(),
        Some(PlaybackEvent::Completed)
    );
    assert_eq!(
        parse_runtime_event("window-closed", Some(99), &items).unwrap(),
        Some(PlaybackEvent::WindowClosed)
    );
    assert!(parse_runtime_event("playing=5 storage=a.ks", Some(99), &items).is_err());
    assert!(parse_runtime_event("line-ready=5 tick=1", Some(99), &items).is_err());
    assert_eq!(
        parse_runtime_event("error=boom", Some(99), &items).unwrap_err(),
        "boom"
    );
}

#[test]
fn recorder_helpers_format_names_manifest_crop_and_audio_padding() {
    assert_eq!(clip_filename(0, 1), "001.mp4");
    assert_eq!(clip_filename(11, 50), "012.mp4");
    assert_eq!(clip_filename(999, 1200), "1000.mp4");

    let clips = vec![ClipRecord {
        index: 0,
        file: "001.mp4".into(),
        speaker: "美羽".into(),
        text: "「早上好\\n\"佑斗\"」".into(),
        position: Position {
            storage: "a.ks".into(),
            label: "*dummy1".into(),
            text_index: NonZeroU32::new(8).unwrap(),
        },
        start_ms: 1200,
        end_ms: 3450,
        duration_ms: 2250,
    }];
    let json = format_manifest_json(&clips);
    assert!(json.contains("\"file\": \"001.mp4\""));
    assert!(json.contains("\"text\": \"「早上好\\\\n\\\"佑斗\\\"」\""));
    assert!(json.contains("\"duration_ms\": 2250"));

    assert_eq!(
        compute_crop_from_rects([92, 69, 1388, 848], [100, 100, 1380, 820]).unwrap(),
        ClientCrop {
            left: 8,
            top: 31,
            right: 8,
            bottom: 28,
            width: 1280,
            height: 720,
        }
    );
    assert!(compute_crop_from_rects([0, 0, 100, 100], [10, 10, 10, 50]).is_err());

    // 1 second elapsed at 48kHz, 0 frames written, 480 incoming frames => pad 47520 frames.
    assert_eq!(
        compute_silence_frames_to_pad(Duration::from_secs(1), 0, 480, 48_000),
        47_520
    );
    // Within 20ms jitter tolerance => no padding.
    assert_eq!(
        compute_silence_frames_to_pad(Duration::from_millis(100), 4320, 480, 48_000),
        0
    );
    // Idle gap > 10ms => pad up to expected.
    assert_eq!(
        compute_silence_frames_to_pad(Duration::from_millis(500), 0, 0, 48_000),
        24_000
    );

    assert_eq!(
        compute_export_scale_filter(DisplayTarget::Default, Some((1280, 720))),
        None
    );
    assert_eq!(
        compute_export_scale_filter(DisplayTarget::BorderlessFullscreen, Some((1920, 1080))),
        None
    );
    assert_eq!(
        compute_export_scale_filter(DisplayTarget::size(1920, 1080).unwrap(), Some((1920, 1080))),
        None
    );
    let fallback_filter =
        compute_export_scale_filter(DisplayTarget::size(1920, 1080).unwrap(), Some((1280, 720)))
            .unwrap();
    assert!(fallback_filter.contains("scale=1920:1080"));
    assert!(fallback_filter.contains("pad=1920:1080"));
}

#[test]
fn parses_display_targets_round_trips_games_config_and_migrates_legacy_playback() {
    assert_eq!(
        "default".parse::<DisplayTarget>().unwrap(),
        DisplayTarget::Default
    );
    assert_eq!(
        "FULLSCREEN".parse::<DisplayTarget>().unwrap(),
        DisplayTarget::BorderlessFullscreen
    );
    assert_eq!(
        "1080p".parse::<DisplayTarget>().unwrap(),
        DisplayTarget::Size {
            width: 1920,
            height: 1080
        }
    );
    assert_eq!(
        "1600×900".parse::<DisplayTarget>().unwrap(),
        DisplayTarget::Size {
            width: 1600,
            height: 900
        }
    );
    assert!("1921x1080".parse::<DisplayTarget>().is_err());
    assert!("100x100".parse::<DisplayTarget>().is_err());
    assert!("not-a-size".parse::<DisplayTarget>().is_err());

    let mut cfg = AppConfig::default();
    assert_eq!(cfg.recording.ffmpeg_path, "auto");
    cfg.general.language = Language::SimplifiedChinese;
    cfg.general.regex = true;
    cfg.general.adapter = "dracuriot".into();
    cfg.general.game_path = r#"D:\SteamLibrary\steamapps\common\Dracu-Riot\dracuriot64.exe"#.into();
    cfg.playback.auto = true;
    cfg.playback.display = DisplayTarget::BorderlessFullscreen;
    let mut dr_opts = GameOptionValues::new();
    dr_opts.insert(OPT_PLAY_LANGUAGE.into(), "zh-CN".into());
    dr_opts.insert(OPT_BILINGUAL.into(), "true".into());
    dr_opts.insert(OPT_SUB_LANGUAGE.into(), "en".into());
    cfg.set_game_options("dracuriot", dr_opts);
    cfg.recording.display = DisplayTarget::size(1920, 1080).unwrap();
    cfg.recording.fps = 60;
    cfg.recording.capture_cursor = true;
    cfg.recording.ffmpeg_path = r"C:\Tools\ffmpeg.exe".into();
    cfg.encoding.export_crf = 15;
    cfg.runtime.ffmpeg_stats_period_ms = 50;

    let toml_text = cfg.to_toml_string();
    assert!(toml_text.contains("[games.dracuriot]"));
    let parsed = AppConfig::parse_toml(&toml_text).unwrap();
    assert_eq!(parsed, cfg);

    // Partial TOML fills defaults; game_options_for returns adapter defaults.
    let partial = r#"
        # partial override
        [general]
        language = "zh-CN" # trailing comment
        game_path = 'C:\Games\Dracu-Riot #1\dracuriot64.exe'

        [playback]
        auto = true

        [recording]
        display = "1080p"
        post_line_wait_ms = 1_200

        [runtime]
        recorder_ready_timeout_ms = 25_000
    "#;
    let partial_cfg = AppConfig::parse_toml(partial).unwrap();
    assert_eq!(partial_cfg.general.language, Language::SimplifiedChinese);
    let partial_dr = partial_cfg.game_options_for(&DracuRiotAdapter);
    assert_eq!(partial_dr.get(OPT_PLAY_LANGUAGE).unwrap(), "auto");
    assert_eq!(partial_dr.get(OPT_BILINGUAL).unwrap(), "false");
    assert_eq!(partial_dr.get(OPT_SUB_LANGUAGE).unwrap(), "ja");
    assert_eq!(
        resolve_subtitle(&partial_dr, Language::SimplifiedChinese),
        SubtitleConfig::new(Language::SimplifiedChinese, false, Language::Japanese)
    );
    assert_eq!(
        partial_cfg.general.game_path,
        r"C:\Games\Dracu-Riot #1\dracuriot64.exe"
    );
    assert_eq!(
        partial_cfg.recording.display,
        DisplayTarget::Size {
            width: 1920,
            height: 1080
        }
    );
    assert_eq!(partial_cfg.recording.post_line_wait_ms, 1200);
    assert_eq!(partial_cfg.recording.fps, AppConfig::default().recording.fps);
    assert_eq!(partial_cfg.runtime.recorder_ready_timeout_ms, 25_000);

    // Legacy [playback] language/bilingual/sub_language keys auto-migrate into [games.dracuriot],
    // while explicit [games.dracuriot] keys take precedence when both exist.
    let legacy = r#"
        [playback]
        language = "zh-CN"
        bilingual = true
        sub_language = "en"

        [games.dracuriot]
        sub_language = "ja"
    "#;
    let migrated = AppConfig::parse_toml(legacy).unwrap();
    let migrated_dr = migrated.game_options_for(&DracuRiotAdapter);
    assert_eq!(migrated_dr.get(OPT_PLAY_LANGUAGE).unwrap(), "zh-CN");
    assert_eq!(migrated_dr.get(OPT_BILINGUAL).unwrap(), "true");
    assert_eq!(migrated_dr.get(OPT_SUB_LANGUAGE).unwrap(), "ja");
    assert_eq!(
        resolve_subtitle(&migrated_dr, Language::Japanese),
        SubtitleConfig::new(Language::SimplifiedChinese, true, Language::Japanese)
    );

    // Reject unknown section/key and out-of-range values.
    assert!(AppConfig::parse_toml("[unknown]\na = 1").unwrap_err().contains("未知配置段"));
    assert!(AppConfig::parse_toml("[recording]\nfoo = 1").unwrap_err().contains("未知配置项"));
    assert!(AppConfig::parse_toml("[recording]\nfps = 240").unwrap_err().contains("fps"));
    assert!(AppConfig::parse_toml("[encoding]\nexport_preset = \"invalid\"").is_err());

    let dir = unique_temp_dir("galc-app-config-test");
    let path = dir.join("nested").join("config.toml");
    assert_eq!(AppConfig::load_or_default(&path).unwrap(), AppConfig::default());
    cfg.save(&path).unwrap();
    assert_eq!(AppConfig::load_or_default(&path).unwrap(), cfg);
    let rec_opts = RecorderOptions::from_config(dir.join("out"), &cfg);
    assert_eq!(rec_opts.fps, 60);
    assert_eq!(
        rec_opts.display,
        DisplayTarget::Size {
            width: 1920,
            height: 1080
        }
    );
    assert_eq!(rec_opts.ffmpeg_stats_period_ms, 50);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn resolves_bundled_ffmpeg_by_precedence() {
    let dir = unique_temp_dir("galc-ffmpeg-deps-test");
    let exe_dir = dir.join("bin");
    let cwd = dir.join("repo");
    let local_appdata = dir.join("localappdata");

    let exe_ffmpeg = exe_dir.join("deps").join("ffmpeg").join("ffmpeg.exe");
    let cwd_ffmpeg = cwd.join("deps").join("ffmpeg").join("ffmpeg.exe");
    let app_ffmpeg = local_appdata
        .join("GalClipper")
        .join("deps")
        .join("ffmpeg")
        .join("ffmpeg.exe");
    fs::create_dir_all(exe_ffmpeg.parent().unwrap()).unwrap();
    fs::create_dir_all(cwd_ffmpeg.parent().unwrap()).unwrap();
    fs::create_dir_all(app_ffmpeg.parent().unwrap()).unwrap();
    fs::write(&exe_ffmpeg, b"exe").unwrap();
    fs::write(&cwd_ffmpeg, b"cwd").unwrap();
    fs::write(&app_ffmpeg, b"app").unwrap();

    // 1. Explicit config wins over everything.
    let res = resolve_ffmpeg_with_roots(
        r"D:\custom\ffmpeg.exe",
        Some(Path::new(r"E:\env\ffmpeg.exe")),
        Some(&exe_dir),
        Some(&cwd),
        Some(&local_appdata),
    );
    assert_eq!(res.source, FfmpegSource::Explicit);
    assert_eq!(res.path, PathBuf::from(r"D:\custom\ffmpeg.exe"));

    // 2. Env GALC_FFMPEG beats bundled dirs when configured is "auto".
    let res = resolve_ffmpeg_with_roots(
        "auto",
        Some(Path::new(r"E:\env\ffmpeg.exe")),
        Some(&exe_dir),
        Some(&cwd),
        Some(&local_appdata),
    );
    assert_eq!(res.source, FfmpegSource::EnvVar);
    assert_eq!(res.path, PathBuf::from(r"E:\env\ffmpeg.exe"));

    // 3. Exe-dir bundled deps beats workspace & appdata.
    let res =
        resolve_ffmpeg_with_roots("auto", None, Some(&exe_dir), Some(&cwd), Some(&local_appdata));
    assert_eq!(res.source, FfmpegSource::BundledExeDir);
    assert_eq!(res.path, exe_ffmpeg);

    // 4. Workspace bundled deps beats appdata & PATH.
    fs::remove_file(&exe_ffmpeg).unwrap();
    let res =
        resolve_ffmpeg_with_roots("ffmpeg", None, Some(&exe_dir), Some(&cwd), Some(&local_appdata));
    assert_eq!(res.source, FfmpegSource::BundledWorkspace);
    assert_eq!(res.path, cwd_ffmpeg);

    // 5. AppLocalDeps beats SystemPath.
    fs::remove_file(&cwd_ffmpeg).unwrap();
    let res =
        resolve_ffmpeg_with_roots("auto", None, Some(&exe_dir), Some(&cwd), Some(&local_appdata));
    assert_eq!(res.source, FfmpegSource::AppLocalDeps);
    assert_eq!(res.path, app_ffmpeg);

    // 6. Falls back to SystemPath "ffmpeg" when no bundled binaries exist.
    fs::remove_file(&app_ffmpeg).unwrap();
    let res =
        resolve_ffmpeg_with_roots("auto", None, Some(&exe_dir), Some(&cwd), Some(&local_appdata));
    assert_eq!(res.source, FfmpegSource::SystemPath);
    assert_eq!(res.path, PathBuf::from("ffmpeg"));

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn parses_steam_autocloud_account_id() {
    let valid = "\"steam_autocloud.vdf\"\r\n{\r\n\t\"accountid\"\t\t\"1067954379\"\r\n}\r\n";
    assert_eq!(
        parse_steam_autocloud_account_id(valid).as_deref(),
        Some("1067954379")
    );
    assert_eq!(parse_steam_autocloud_account_id("\"other\" \"123\""), None);
    assert_eq!(parse_steam_autocloud_account_id("\"accountid\" \"\""), None);
    assert_eq!(parse_steam_autocloud_account_id("\"accountid\" 123"), None);
    assert_eq!(
        parse_steam_autocloud_account_id("\"accountid\" \"12\"3\""),
        None
    );
}

#[test]
fn seeds_isolated_save_data_with_steam_priority_and_appdata_fallback() {
    let dir = unique_temp_dir("galc-seed-test");
    let data_dir = dir.join("data");
    let steam_dir = dir.join("steam");
    let appdata_dir = dir.join("appdata");
    fs::create_dir_all(&data_dir).unwrap();
    fs::create_dir_all(&steam_dir).unwrap();
    fs::create_dir_all(&appdata_dir).unwrap();

    fs::write(steam_dir.join("datasc.ksd"), b"steam-sc").unwrap();
    fs::write(steam_dir.join("unrelated.txt"), b"ignore").unwrap();
    fs::write(appdata_dir.join("datasc.ksd"), b"appdata-sc").unwrap();
    fs::write(appdata_dir.join("datasu.ksd"), b"appdata-su").unwrap();
    fs::write(appdata_dir.join("dracuriot64.cfu"), b"cfu-64").unwrap();
    fs::write(appdata_dir.join("other.png"), b"ignore").unwrap();

    seed_isolated_save_data(&data_dir, Some(&steam_dir), Some(&appdata_dir));

    assert_eq!(fs::read(data_dir.join("datasc.ksd")).unwrap(), b"steam-sc");
    assert_eq!(fs::read(data_dir.join("datasu.ksd")).unwrap(), b"appdata-su");
    assert_eq!(
        fs::read(data_dir.join("dracuriot64.cfu")).unwrap(),
        b"cfu-64"
    );
    assert!(!data_dir.join("unrelated.txt").exists());
    assert!(!data_dir.join("other.png").exists());

    let _ = fs::remove_dir_all(&dir);
}

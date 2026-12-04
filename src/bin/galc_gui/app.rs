use crate::galc_gui::text_input::{TextInput, TextInputEvent};
use crate::galc_gui::theme;
use galclipper::config::default_config_path;
use galclipper::favorites::{current_unix_ms, default_favorites_path};
use galclipper::recorder::MAX_FPS;
use galclipper::{
    AdapterStatus, AppConfig, DialogueRow, FavoriteEntry, FavoritesStore, GameAdapter,
    GameCapabilities, GameDescriptor, GameOptionKind, GameOptionSpec, GameOptionValues, Language,
    PlaybackEvent, PlaybackMode, PlaybackObserver, PlaybackOptions, PlaybackOutcome,
    RecorderOptions, RecordingHint, SearchMode, SegmentRecorder, TableSelection, TransitionKind,
    default_registry, option_is_visible, resolve_ffmpeg, search_with_mode, workflow,
};
use gpui::{
    AnyElement, App, ClickEvent, Context, DragMoveEvent, Entity, FocusHandle, Focusable,
    MouseButton, MouseDownEvent, PathPromptOptions, SharedString, Subscription,
    UniformListScrollHandle, Window, div, point, prelude::*, px, rgb, uniform_list,
};
use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

#[derive(Debug, Clone, PartialEq, Eq)]
enum ActiveView {
    Search,
    Favorites(String),
    Settings,
}

#[derive(Debug, Clone)]
struct FavoriteDragPayload {
    folder_id: String,
    indices: Vec<usize>,
    label: SharedString,
}

struct FavoriteDragPreview {
    label: SharedString,
}

impl Render for FavoriteDragPreview {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .px_3()
            .py_1p5()
            .rounded_md()
            .bg(rgb(theme::BG_SIDEBAR))
            .border_1()
            .border_color(rgb(theme::ACCENT_BLUE))
            .shadow_md()
            .text_xs()
            .text_color(rgb(theme::TEXT_PRIMARY))
            .child(self.label.clone())
    }
}

#[derive(Debug, Clone)]
struct AdapterInfo {
    id: String,
    display_name: String,
    engine: String,
    capabilities: GameCapabilities,
    runtime_options: &'static [GameOptionSpec],
}

fn language_label(lang: Language) -> &'static str {
    match lang {
        Language::Japanese => "日语 ja",
        Language::SimplifiedChinese => "简中 zh-CN",
        Language::TraditionalChinese => "繁中 zh-TW",
        Language::English => "英语 en",
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum StatusTone {
    Info,
    Success,
    Error,
}

#[derive(Debug, Clone)]
enum ModalKind {
    PickFavorite {
        entries: Vec<FavoriteEntry>,
        checked_folder_ids: BTreeSet<String>,
        is_single_edit: bool,
        error: Option<String>,
    },
    CreateFolder {
        pending_entries: Option<Vec<FavoriteEntry>>,
        error: Option<String>,
    },
    RenameFolder {
        folder_id: String,
        error: Option<String>,
    },
    DeleteFolder {
        folder_id: String,
        folder_name: String,
    },
}

#[derive(Debug, Default)]
struct JobProgress {
    message: String,
    tone: Option<StatusTone>,
    finished: bool,
    succeeded: bool,
}

struct GuiPlaybackObserver {
    total: usize,
    is_recording: bool,
    progress: Arc<Mutex<JobProgress>>,
    recorder: Option<SegmentRecorder>,
}

impl GuiPlaybackObserver {
    fn update_status(&self, msg: impl Into<String>, tone: StatusTone) {
        if let Ok(mut guard) = self.progress.lock() {
            guard.message = msg.into();
            guard.tone = Some(tone);
        }
    }
}

impl PlaybackObserver for GuiPlaybackObserver {
    fn on_event(&mut self, event: &PlaybackEvent) -> Result<(), Box<dyn std::error::Error>> {
        if let Some(rec) = self.recorder.as_mut() {
            rec.on_event(event)?;
        }
        match event {
            PlaybackEvent::SessionStarted { .. } => {
                self.update_status("游戏进程已启动，正在初始化场景...", StatusTone::Info);
            }
            PlaybackEvent::WindowReady { .. } => {
                if self.is_recording {
                    self.update_status("游戏窗口就绪，正在同步音视频采集...", StatusTone::Info);
                }
            }
            PlaybackEvent::LineStarted { index, .. } => {
                let verb = if self.is_recording { "录制" } else { "播放" };
                self.update_status(
                    format!("正在{verb}第 {}/{} 条台词...", index + 1, self.total),
                    StatusTone::Info,
                );
            }
            PlaybackEvent::Completed => {
                if self.is_recording {
                    self.update_status("播放结束，正在切片导出 MP4...", StatusTone::Info);
                }
            }
            PlaybackEvent::WindowClosed => {
                self.update_status("游戏窗口已关闭", StatusTone::Info);
            }
            PlaybackEvent::RecorderSynced { .. }
            | PlaybackEvent::LineReady { .. }
            | PlaybackEvent::LineFinished { .. } => {}
        }
        Ok(())
    }
}

struct SettingsInputs {
    game_path: Entity<TextInput>,
    playback_display: Entity<TextInput>,
    playback_transition_ms: Entity<TextInput>,
    recording_display: Entity<TextInput>,
    recording_fps: Entity<TextInput>,
    post_line_wait_ms: Entity<TextInput>,
    recording_transition_ms: Entity<TextInput>,
    ffmpeg_path: Entity<TextInput>,
    capture_preset: Entity<TextInput>,
    capture_crf: Entity<TextInput>,
    capture_gop: Entity<TextInput>,
    export_preset: Entity<TextInput>,
    export_crf: Entity<TextInput>,
    audio_bitrate_kbps: Entity<TextInput>,
    startup_timeout_secs: Entity<TextInput>,
    window_find_timeout_secs: Entity<TextInput>,
    first_frame_timeout_secs: Entity<TextInput>,
    recorder_ready_timeout_ms: Entity<TextInput>,
    window_settle_ms: Entity<TextInput>,
    heartbeat_interval_ms: Entity<TextInput>,
    ffmpeg_stats_period_ms: Entity<TextInput>,
}

struct SettingsDraft {
    language: Language,
    regex: bool,
    playback_auto: bool,
    playback_transition: TransitionKind,
    recording_transition: TransitionKind,
    capture_cursor: bool,
    game_options: BTreeMap<String, GameOptionValues>,
}

pub struct GalClipperApp {
    focus_handle: FocusHandle,
    adapters: Vec<AdapterInfo>,
    selected_adapter_idx: usize,

    config_path: Option<PathBuf>,
    config: AppConfig,
    favorites_path: Option<PathBuf>,
    favorites: FavoritesStore,

    active_view: ActiveView,
    catalog_cache: Option<(String, String)>,

    // Search state
    speaker_input: Entity<TextInput>,
    keyword_input: Entity<TextInput>,
    search_language: Language,
    search_regex: bool,
    search_rows: Vec<DialogueRow>,
    search_selection: TableSelection,

    // Favorites view selection & drag state
    favorites_selection: TableSelection,
    drag_insert_before: Option<usize>,

    // Playback & recording toolbar state
    auto_mode: bool,
    game_options: BTreeMap<String, GameOptionValues>,
    record_enabled: bool,
    record_dir_input: Entity<TextInput>,
    is_busy: bool,

    // Table scroll state
    table_scroll_handle: UniformListScrollHandle,

    // Status banner
    status_message: String,
    status_tone: StatusTone,

    // Modal state
    modal: Option<ModalKind>,
    modal_input: Entity<TextInput>,

    // Settings view state
    settings_draft: SettingsDraft,
    settings_inputs: SettingsInputs,

    _subscriptions: Vec<Subscription>,
}

impl Focusable for GalClipperApp {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl GalClipperApp {
    pub fn new(_window: &mut Window, cx: &mut Context<Self>) -> Self {
        let registry = default_registry();
        let (adapters, initial_game_options): (Vec<AdapterInfo>, BTreeMap<String, GameOptionValues>) = {
            let mut list = Vec::new();
            let mut opts = BTreeMap::new();
            for a in registry.list() {
                let d: GameDescriptor = a.descriptor();
                let caps = a.capabilities();
                let specs = a.runtime_options();
                opts.insert(d.id.to_owned(), BTreeMap::new());
                list.push(AdapterInfo {
                    id: d.id.to_owned(),
                    display_name: d.display_name.to_owned(),
                    engine: d.engine.to_owned(),
                    capabilities: caps,
                    runtime_options: specs,
                });
            }
            (list, opts)
        };

        let (config_path, config, cfg_err) = match default_config_path() {
            Ok(path) => match AppConfig::load_or_default(&path) {
                Ok(cfg) => (Some(path), cfg, None),
                Err(err) => (Some(path), AppConfig::default(), Some(err.to_string())),
            },
            Err(err) => (None, AppConfig::default(), Some(err)),
        };

        let mut resolved_game_options = initial_game_options;
        for adapter in registry.list() {
            let id = adapter.descriptor().id;
            resolved_game_options.insert(id.to_owned(), config.game_options_for(adapter));
        }

        let (favorites_path, favorites, fav_err) = match default_favorites_path() {
            Ok(path) => match FavoritesStore::load_or_default(&path) {
                Ok(store) => (Some(path), store, None),
                Err(err) => (Some(path), FavoritesStore::default(), Some(err.to_string())),
            },
            Err(err) => (None, FavoritesStore::default(), Some(err)),
        };

        let selected_adapter_idx = if !config.general.adapter.trim().is_empty() {
            adapters
                .iter()
                .position(|a| a.id.eq_ignore_ascii_case(config.general.adapter.trim()))
                .unwrap_or(0)
        } else {
            adapters
                .iter()
                .position(|a| a.capabilities.status == AdapterStatus::Ready)
                .unwrap_or(0)
        };

        let speaker_input =
            cx.new(|cx| TextInput::new(cx, "角色名（留空搜全部角色，支持多人台词）"));
        let keyword_input = cx.new(|cx| TextInput::new(cx, "关键词或正则表达式"));
        let record_dir_input =
            cx.new(|cx| TextInput::new(cx, "视频输出文件夹路径（可点击右侧选择）"));
        let modal_input = cx.new(|cx| TextInput::new(cx, "请输入名称..."));

        let settings_inputs = SettingsInputs {
            game_path: cx.new(|cx| TextInput::new(cx, "留空自动探测 Steam 安装目录")),
            playback_display: cx.new(|cx| TextInput::new(cx, "default / fullscreen / 1080p / 1920x1080")),
            playback_transition_ms: cx.new(|cx| TextInput::new(cx, "0-10000")),
            recording_display: cx.new(|cx| TextInput::new(cx, "default / fullscreen / 1080p / 1920x1080")),
            recording_fps: cx.new(|cx| TextInput::new(cx, "15-60")),
            post_line_wait_ms: cx.new(|cx| TextInput::new(cx, "0-5000")),
            recording_transition_ms: cx.new(|cx| TextInput::new(cx, "0-10000")),
            ffmpeg_path: cx.new(|cx| TextInput::new(cx, "auto（优先使用软件内置 deps/ffmpeg/ffmpeg.exe）")),
            capture_preset: cx.new(|cx| TextInput::new(cx, "ultrafast")),
            capture_crf: cx.new(|cx| TextInput::new(cx, "0-51")),
            capture_gop: cx.new(|cx| TextInput::new(cx, "1-600")),
            export_preset: cx.new(|cx| TextInput::new(cx, "medium")),
            export_crf: cx.new(|cx| TextInput::new(cx, "0-51")),
            audio_bitrate_kbps: cx.new(|cx| TextInput::new(cx, "64-512")),
            startup_timeout_secs: cx.new(|cx| TextInput::new(cx, "5-600")),
            window_find_timeout_secs: cx.new(|cx| TextInput::new(cx, "1-120")),
            first_frame_timeout_secs: cx.new(|cx| TextInput::new(cx, "1-120")),
            recorder_ready_timeout_ms: cx.new(|cx| TextInput::new(cx, "1000-120000")),
            window_settle_ms: cx.new(|cx| TextInput::new(cx, "0-5000")),
            heartbeat_interval_ms: cx.new(|cx| TextInput::new(cx, "10-1000")),
            ffmpeg_stats_period_ms: cx.new(|cx| TextInput::new(cx, "20-2000")),
        };

        let mut subscriptions = Vec::new();
        subscriptions.push(cx.subscribe(&speaker_input, |this, _, event: &TextInputEvent, cx| {
            if matches!(event, TextInputEvent::Submit(_)) {
                this.run_search(cx);
            }
        }));
        subscriptions.push(cx.subscribe(&keyword_input, |this, _, event: &TextInputEvent, cx| {
            if matches!(event, TextInputEvent::Submit(_)) {
                this.run_search(cx);
            }
        }));
        subscriptions.push(cx.subscribe(&modal_input, |this, _, event: &TextInputEvent, cx| {
            if matches!(event, TextInputEvent::Submit(_)) {
                this.submit_modal_enter(cx);
            }
        }));

        let settings_draft = SettingsDraft {
            language: config.general.language,
            regex: config.general.regex,
            playback_auto: config.playback.auto,
            playback_transition: config.playback.transition,
            recording_transition: config.recording.transition,
            capture_cursor: config.recording.capture_cursor,
            game_options: resolved_game_options.clone(),
        };

        let (status_message, status_tone) = match (cfg_err, fav_err) {
            (Some(err), _) | (_, Some(err)) => (err, StatusTone::Error),
            _ => (
                "就绪：输入角色名与关键词（支持正则）并搜索，双击任意行快速预览播放。".into(),
                StatusTone::Info,
            ),
        };

        let initial_lang = adapters
            .get(selected_adapter_idx)
            .map(|a| {
                if a.capabilities
                    .supported_languages
                    .contains(&config.general.language)
                {
                    config.general.language
                } else {
                    a.capabilities.supported_languages[0]
                }
            })
            .unwrap_or(config.general.language);

        let mut app = Self {
            focus_handle: cx.focus_handle(),
            adapters,
            selected_adapter_idx,
            config_path,
            search_language: initial_lang,
            search_regex: config.general.regex,
            auto_mode: config.playback.auto,
            game_options: resolved_game_options,
            config,
            favorites_path,
            favorites,
            active_view: ActiveView::Search,
            catalog_cache: None,
            speaker_input,
            keyword_input,
            search_rows: Vec::new(),
            search_selection: TableSelection::default(),
            favorites_selection: TableSelection::default(),
            drag_insert_before: None,
            record_enabled: false,
            record_dir_input,
            is_busy: false,
            table_scroll_handle: UniformListScrollHandle::new(),
            status_message,
            status_tone,
            modal: None,
            modal_input,
            settings_draft,
            settings_inputs,
            _subscriptions: subscriptions,
        };

        app.sync_settings_inputs_from_config(cx);
        app.preload_catalog();
        app
    }

    fn current_adapter(&self) -> Option<&AdapterInfo> {
        self.adapters.get(self.selected_adapter_idx)
    }

    fn current_adapter_id(&self) -> Option<&str> {
        self.current_adapter().map(|a| a.id.as_str())
    }

    fn current_adapter_name(&self) -> &str {
        self.current_adapter()
            .map(|a| a.display_name.as_str())
            .unwrap_or("未找到游戏适配器")
    }

    fn current_adapter_status(&self) -> AdapterStatus {
        self.current_adapter()
            .map(|a| a.capabilities.status)
            .unwrap_or(AdapterStatus::Ready)
    }

    fn select_adapter(&mut self, idx: usize, cx: &mut Context<Self>) {
        if idx >= self.adapters.len() {
            return;
        }
        self.selected_adapter_idx = idx;
        self.search_rows.clear();
        self.search_selection.clear();
        self.drag_insert_before = None;
        if let Some(info) = self.adapters.get(idx) {
            if !info
                .capabilities
                .supported_languages
                .contains(&self.search_language)
            {
                self.search_language = info.capabilities.supported_languages[0];
            }
            if matches!(info.capabilities.status, AdapterStatus::Planned { .. }) {
                if matches!(self.active_view, ActiveView::Favorites(_)) {
                    self.active_view = ActiveView::Search;
                }
            } else {
                self.preload_catalog();
            }
        }
        cx.notify();
    }

    fn preload_catalog(&mut self) {
        let Some(info) = self.current_adapter() else {
            return;
        };
        if matches!(info.capabilities.status, AdapterStatus::Planned { .. }) {
            return;
        }
        let adapter_id = info.id.clone();
        if let Err(err) = self.ensure_catalog_loaded(&adapter_id) {
            self.status_message = err;
            self.status_tone = StatusTone::Error;
        }
    }

    fn ensure_catalog_loaded(&mut self, adapter_id: &str) -> Result<&str, String> {
        let needs_load = self
            .catalog_cache
            .as_ref()
            .is_none_or(|(cached_id, _)| cached_id != adapter_id);
        if needs_load {
            let registry = default_registry();
            let adapter = registry
                .find(adapter_id)
                .ok_or_else(|| format!("未知游戏适配器：{adapter_id}"))?;
            let path = workflow::catalog_path_for(adapter)?;
            let content = workflow::load_catalog(&path).map_err(|e| e.to_string())?;
            self.catalog_cache = Some((adapter_id.to_owned(), content));
        }
        Ok(self
            .catalog_cache
            .as_ref()
            .map(|(_, content)| content.as_str())
            .unwrap_or(""))
    }

    fn set_status(&mut self, message: impl Into<String>, tone: StatusTone, cx: &mut Context<Self>) {
        self.status_message = message.into();
        self.status_tone = tone;
        cx.notify();
    }

    fn run_search(&mut self, cx: &mut Context<Self>) {
        let speaker = self.speaker_input.read(cx).value().trim().to_owned();
        let keyword = self.keyword_input.read(cx).value().trim().to_owned();
        if keyword.is_empty() {
            self.set_status("请输入关键词或正则表达式后再搜索", StatusTone::Error, cx);
            return;
        }
        let Some(adapter_id) = self.current_adapter_id().map(str::to_owned) else {
            self.set_status("没有可用的游戏适配器", StatusTone::Error, cx);
            return;
        };
        let language = self.search_language;
        let mode = if self.search_regex {
            SearchMode::Regex
        } else {
            SearchMode::Literal
        };

        if let Err(err) = self.ensure_catalog_loaded(&adapter_id) {
            self.set_status(err, StatusTone::Error, cx);
            return;
        }
        let catalog = self
            .catalog_cache
            .as_ref()
            .map(|(_, s)| s.as_str())
            .unwrap_or("");
        let registry = default_registry();
        let Some(adapter) = registry.find(&adapter_id) else {
            self.set_status(format!("未知游戏适配器：{adapter_id}"), StatusTone::Error, cx);
            return;
        };

        match search_with_mode(catalog, &speaker, &keyword, language, mode) {
            Ok(hits) => {
                self.search_rows = hits
                    .iter()
                    .map(|hit| {
                        let pos_label = adapter.format_position(&hit.position);
                        DialogueRow::from_search_hit(adapter_id.clone(), language, pos_label, hit)
                    })
                    .collect();
                self.search_selection.clear();
                self.drag_insert_before = None;
                self.active_view = ActiveView::Search;
                let count = self.search_rows.len();
                let mode_tag = if self.search_regex { "正则" } else { "文本" };
                let speaker_tag = if speaker.is_empty() {
                    "全部角色"
                } else {
                    speaker.as_str()
                };
                self.set_status(
                    if count == 0 {
                        format!("未找到匹配台词（角色：{speaker_tag}，语言：{language}，模式：{mode_tag}）")
                    } else {
                        format!(
                            "共找到 {count} 条台词（角色：{speaker_tag}，语言：{language}，模式：{mode_tag}）— 双击单条快速播放，或勾选多条后播放/录制"
                        )
                    },
                    if count == 0 {
                        StatusTone::Info
                    } else {
                        StatusTone::Success
                    },
                    cx,
                );
            }
            Err(err) => {
                self.set_status(err, StatusTone::Error, cx);
            }
        }
    }

    fn current_rows(&self) -> Vec<DialogueRow> {
        match &self.active_view {
            ActiveView::Search => self.search_rows.clone(),
            ActiveView::Favorites(folder_id) => {
                let registry = default_registry();
                self.favorites
                    .folder(folder_id)
                    .map(|folder| {
                        folder
                            .items
                            .iter()
                            .map(|entry| {
                                let label = registry
                                    .find(&entry.adapter_id)
                                    .map(|a| a.format_position(&entry.position))
                                    .unwrap_or_else(|| entry.position.to_string());
                                DialogueRow::from_favorite(entry, label)
                            })
                            .collect()
                    })
                    .unwrap_or_default()
            }
            ActiveView::Settings => Vec::new(),
        }
    }

    fn active_selection(&self) -> &TableSelection {
        match self.active_view {
            ActiveView::Search => &self.search_selection,
            ActiveView::Favorites(_) => &self.favorites_selection,
            ActiveView::Settings => &self.search_selection,
        }
    }

    fn active_selection_mut(&mut self) -> &mut TableSelection {
        match self.active_view {
            ActiveView::Search => &mut self.search_selection,
            ActiveView::Favorites(_) => &mut self.favorites_selection,
            ActiveView::Settings => &mut self.search_selection,
        }
    }

    fn persist_favorites(&mut self) -> Result<(), String> {
        let Some(path) = self.favorites_path.as_ref() else {
            return Err("未确定收藏夹存储路径，无法保存".into());
        };
        self.favorites.save(path).map_err(|e| e.to_string())
    }

    fn prompt_folder_into_input(&mut self, target: Entity<TextInput>, title: &'static str, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(SharedString::from(title)),
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = rx.await
                && let Some(path) = paths.into_iter().next()
            {
                let path_str = path.to_string_lossy().into_owned();
                let _ = cx.update(|cx| {
                    target.update(cx, |input, cx| input.set_value(path_str, cx));
                    let _ = this.update(cx, |_, cx| cx.notify());
                });
            }
        })
        .detach();
    }

    fn launch_rows(
        &mut self,
        rows: Vec<DialogueRow>,
        record: bool,
        preview_single: bool,
        cx: &mut Context<Self>,
    ) {
        if self.is_busy {
            self.set_status("已有播放或录制任务正在执行，请等待当前任务完成", StatusTone::Error, cx);
            return;
        }
        if rows.is_empty() {
            self.set_status("请至少选择一条台词", StatusTone::Error, cx);
            return;
        }

        let adapter_id = rows[0].adapter_id.clone();
        if rows.iter().any(|r| r.adapter_id != adapter_id) {
            self.set_status("所选台词来自不同游戏适配器，请分开播放或录制", StatusTone::Error, cx);
            return;
        }

        let record_dir = if record {
            let raw = self.record_dir_input.read(cx).value().trim().to_owned();
            if raw.is_empty() {
                self.set_status("启用录制时必须先指定视频输出文件夹路径", StatusTone::Error, cx);
                return;
            }
            Some(PathBuf::from(raw))
        } else {
            None
        };

        let config = self.config.clone();
        let explicit_game = if !config.general.game_path.trim().is_empty() {
            Some(PathBuf::from(config.general.game_path.trim()))
        } else {
            None
        };
        let registry = default_registry();
        let adapter_ref = registry.find(&adapter_id);
        let fallback_language = rows[0].language;
        let game_options = self
            .game_options
            .get(&adapter_id)
            .cloned()
            .unwrap_or_else(|| adapter_ref.map(|a| a.default_runtime_options()).unwrap_or_default());
        let option_hint = adapter_ref
            .and_then(|a| a.format_runtime_summary(&game_options, fallback_language))
            .map(|s| format!("，{s}"))
            .unwrap_or_default();
        let items: Vec<_> = rows.iter().map(DialogueRow::to_playback_item).collect();
        let total = items.len();
        let auto = self.auto_mode;

        let progress = Arc::new(Mutex::new(JobProgress {
            message: if record {
                format!("准备自动播放并录制 {total} 条台词{option_hint}...")
            } else if preview_single {
                format!(
                    "正在快速预览台词{}：[{}] {}",
                    option_hint, rows[0].speaker, rows[0].text
                )
            } else {
                format!("正在启动游戏播放 {total} 条台词{option_hint}...")
            },
            tone: Some(StatusTone::Info),
            finished: false,
            succeeded: false,
        }));

        self.is_busy = true;
        self.status_message = progress
            .lock()
            .map(|p| p.message.clone())
            .unwrap_or_default();
        self.status_tone = StatusTone::Info;
        cx.notify();

        let worker_progress = Arc::clone(&progress);
        std::thread::spawn(move || {
            let outcome_result: Result<String, String> = (|| {
                let registry = default_registry();
                let adapter: &dyn GameAdapter = registry
                    .find(&adapter_id)
                    .ok_or_else(|| format!("未知游戏适配器：{adapter_id}"))?;

                let runtime = config.runtime_tuning();
                if let Some(output_dir) = record_dir {
                    let rec_opts = RecorderOptions::from_config(output_dir.clone(), &config);
                    let recorder = SegmentRecorder::new(items.clone(), rec_opts)
                        .map_err(|e| e.to_string())?;
                    let mut observer = GuiPlaybackObserver {
                        total,
                        is_recording: true,
                        progress: Arc::clone(&worker_progress),
                        recorder: Some(recorder),
                    };
                    let outcome = workflow::play_items(
                        adapter,
                        explicit_game.as_deref(),
                        items,
                        PlaybackOptions {
                            mode: PlaybackMode::Automated,
                            transition: config.recording_transition(),
                            display: config.recording.display,
                            fallback_language,
                            game_options,
                            recording: Some(RecordingHint {
                                post_line_wait_ms: config.recording.post_line_wait_ms,
                            }),
                            runtime,
                        },
                        &mut observer,
                    )
                    .map_err(|e| e.to_string())?;
                    let recorder = observer
                        .recorder
                        .take()
                        .ok_or_else(|| "内部录制状态缺失".to_owned())?;
                    if outcome == PlaybackOutcome::WindowClosed {
                        return Err("游戏窗口提前关闭，录制未完成".into());
                    }
                    let clips = recorder.finalize().map_err(|e| e.to_string())?;
                    Ok(format!(
                        "录制完成：已导出 {} 个独立视频至 {}（含 manifest.json）",
                        clips.len(),
                        output_dir.display()
                    ))
                } else {
                    let mut observer = GuiPlaybackObserver {
                        total,
                        is_recording: false,
                        progress: Arc::clone(&worker_progress),
                        recorder: None,
                    };
                    let mode = if auto {
                        PlaybackMode::Automated
                    } else {
                        PlaybackMode::Interactive
                    };
                    let outcome = workflow::play_items(
                        adapter,
                        explicit_game.as_deref(),
                        items,
                        PlaybackOptions {
                            mode,
                            transition: config.playback_transition(),
                            display: config.playback.display,
                            fallback_language,
                            game_options,
                            recording: None,
                            runtime,
                        },
                        &mut observer,
                    )
                    .map_err(|e| e.to_string())?;
                    Ok(match outcome {
                        PlaybackOutcome::Completed => format!("播放完成（共 {total} 条）"),
                        PlaybackOutcome::WindowClosed => "播放窗口已关闭".to_owned(),
                    })
                }
            })();

            if let Ok(mut guard) = worker_progress.lock() {
                guard.finished = true;
                match outcome_result {
                    Ok(msg) => {
                        guard.succeeded = true;
                        guard.message = msg;
                        guard.tone = Some(StatusTone::Success);
                    }
                    Err(err) => {
                        guard.succeeded = false;
                        guard.message = err;
                        guard.tone = Some(StatusTone::Error);
                    }
                }
            }
        });

        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(120))
                    .await;
                let snapshot = progress.lock().ok().map(|g| {
                    (
                        g.message.clone(),
                        g.tone.clone().unwrap_or(StatusTone::Info),
                        g.finished,
                    )
                });
                let Some((msg, tone, finished)) = snapshot else {
                    break;
                };
                let stop = cx
                    .update(|cx| {
                        this.update(cx, |app, cx| {
                            app.status_message = msg;
                            app.status_tone = tone;
                            if finished {
                                app.is_busy = false;
                            }
                            cx.notify();
                        })
                        .is_err()
                    })
                    .unwrap_or(true);
                if finished || stop {
                    break;
                }
            }
        })
        .detach();
    }

    fn play_selected(&mut self, record: bool, cx: &mut Context<Self>) {
        let rows = self.current_rows();
        let indices = self.active_selection().selected_indices();
        let chosen: Vec<DialogueRow> = indices
            .into_iter()
            .filter_map(|i| rows.get(i).cloned())
            .collect();
        self.launch_rows(chosen, record, false, cx);
    }

    fn open_pick_favorite_modal(
        &mut self,
        entries: Vec<FavoriteEntry>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if entries.is_empty() {
            self.set_status("请先选择要收藏的台词", StatusTone::Error, cx);
            return;
        }
        let is_single_edit = entries.len() == 1;
        let checked_folder_ids: BTreeSet<String> = if is_single_edit {
            let entry = &entries[0];
            let existing: BTreeSet<String> = self
                .favorites
                .folders_containing(&entry.adapter_id, &entry.position, entry.language)
                .into_iter()
                .map(str::to_owned)
                .collect();
            if existing.is_empty() {
                self.favorites
                    .folders
                    .first()
                    .map(|f| f.id.clone())
                    .into_iter()
                    .collect()
            } else {
                existing
            }
        } else {
            self.favorites
                .folders
                .first()
                .map(|f| f.id.clone())
                .into_iter()
                .collect()
        };
        self.modal_input.update(cx, |input, cx| input.set_value("", cx));
        self.modal = Some(ModalKind::PickFavorite {
            entries,
            checked_folder_ids,
            is_single_edit,
            error: None,
        });
        window.focus(&self.modal_input.focus_handle(cx));
        cx.notify();
    }

    fn open_create_folder_modal(
        &mut self,
        pending_entries: Option<Vec<FavoriteEntry>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.modal_input.update(cx, |input, cx| input.set_value("", cx));
        self.modal = Some(ModalKind::CreateFolder {
            pending_entries,
            error: None,
        });
        window.focus(&self.modal_input.focus_handle(cx));
        cx.notify();
    }

    fn open_rename_folder_modal(
        &mut self,
        folder_id: String,
        current_name: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.modal_input
            .update(cx, |input, cx| input.set_value(current_name, cx));
        self.modal = Some(ModalKind::RenameFolder {
            folder_id,
            error: None,
        });
        window.focus(&self.modal_input.focus_handle(cx));
        cx.notify();
    }

    fn submit_modal_enter(&mut self, cx: &mut Context<Self>) {
        let Some(modal) = self.modal.clone() else {
            return;
        };
        match modal {
            ModalKind::PickFavorite { .. } => self.create_folder_inside_picker(cx),
            ModalKind::CreateFolder { .. } => self.confirm_create_folder(cx),
            ModalKind::RenameFolder { .. } => self.confirm_rename_folder(cx),
            ModalKind::DeleteFolder { .. } => self.confirm_delete_folder(cx),
        }
    }

    fn create_folder_inside_picker(&mut self, cx: &mut Context<Self>) {
        let name = self.modal_input.read(cx).value().trim().to_owned();
        let Some(ModalKind::PickFavorite {
            entries,
            mut checked_folder_ids,
            is_single_edit,
            ..
        }) = self.modal.as_ref().cloned()
        else {
            return;
        };
        match self.favorites.create_folder(&name) {
            Ok(new_id) => {
                if let Err(err) = self.persist_favorites() {
                    self.modal = Some(ModalKind::PickFavorite {
                        entries,
                        checked_folder_ids,
                        is_single_edit,
                        error: Some(err),
                    });
                } else {
                    checked_folder_ids.insert(new_id);
                    self.modal_input.update(cx, |i, cx| i.set_value("", cx));
                    self.modal = Some(ModalKind::PickFavorite {
                        entries,
                        checked_folder_ids,
                        is_single_edit,
                        error: None,
                    });
                }
            }
            Err(err) => {
                self.modal = Some(ModalKind::PickFavorite {
                    entries,
                    checked_folder_ids,
                    is_single_edit,
                    error: Some(err),
                });
            }
        }
        cx.notify();
    }

    fn sync_single_entry_folders_from_modal(
        &mut self,
        entries: Vec<FavoriteEntry>,
        checked_folder_ids: BTreeSet<String>,
        cx: &mut Context<Self>,
    ) {
        let ids: Vec<String> = checked_folder_ids.iter().cloned().collect();
        match self.favorites.sync_entry_folders(&entries[0], &ids) {
            Ok((added, removed)) => {
                if let Err(err) = self.persist_favorites() {
                    self.modal = Some(ModalKind::PickFavorite {
                        entries,
                        checked_folder_ids,
                        is_single_edit: true,
                        error: Some(err),
                    });
                    cx.notify();
                    return;
                }
                if let ActiveView::Favorites(cur_id) = &self.active_view {
                    let new_len = self
                        .favorites
                        .folder(cur_id)
                        .map(|f| f.items.len())
                        .unwrap_or(0);
                    self.favorites_selection.retain_in_bounds(new_len);
                }
                self.modal = None;
                let summary = if ids.is_empty() && removed > 0 {
                    "已将该台词从所有收藏夹中取消收藏".to_owned()
                } else if added > 0 && removed > 0 {
                    format!("已更新收藏：加入 {added} 个收藏夹，移出 {removed} 个收藏夹")
                } else if added > 0 {
                    format!("已收藏到 {added} 个收藏夹（当前共属于 {} 个收藏夹）", ids.len())
                } else if removed > 0 {
                    format!("已从 {removed} 个收藏夹移出（当前共属于 {} 个收藏夹）", ids.len())
                } else {
                    "收藏夹归属未发生变化".to_owned()
                };
                self.set_status(
                    summary,
                    if added > 0 || removed > 0 {
                        StatusTone::Success
                    } else {
                        StatusTone::Info
                    },
                    cx,
                );
            }
            Err(err) => {
                self.modal = Some(ModalKind::PickFavorite {
                    entries,
                    checked_folder_ids,
                    is_single_edit: true,
                    error: Some(err),
                });
                cx.notify();
            }
        }
    }

    fn confirm_pick_favorite(&mut self, cx: &mut Context<Self>) {
        let Some(ModalKind::PickFavorite {
            entries,
            checked_folder_ids,
            is_single_edit,
            ..
        }) = self.modal.clone()
        else {
            return;
        };
        if is_single_edit {
            self.sync_single_entry_folders_from_modal(entries, checked_folder_ids, cx);
            return;
        }
        let ids: Vec<String> = checked_folder_ids.iter().cloned().collect();
        if ids.is_empty() {
            self.modal = Some(ModalKind::PickFavorite {
                entries,
                checked_folder_ids,
                is_single_edit: false,
                error: Some("请至少勾选一个目标收藏夹".into()),
            });
            cx.notify();
            return;
        }
        match self.favorites.add_items_to_folders(&ids, &entries) {
            Ok((added, skipped)) => {
                if let Err(err) = self.persist_favorites() {
                    self.modal = Some(ModalKind::PickFavorite {
                        entries,
                        checked_folder_ids,
                        is_single_edit: false,
                        error: Some(err),
                    });
                    cx.notify();
                } else {
                    self.modal = None;
                    let summary = if skipped > 0 {
                        format!(
                            "已将选中台词加入 {} 个收藏夹（新增 {added} 条，跳过 {skipped} 条重复项）",
                            ids.len()
                        )
                    } else {
                        format!("已将选中台词收藏到 {} 个收藏夹（共 {added} 条）", ids.len())
                    };
                    self.set_status(summary, StatusTone::Success, cx);
                }
            }
            Err(err) => {
                self.modal = Some(ModalKind::PickFavorite {
                    entries,
                    checked_folder_ids,
                    is_single_edit: false,
                    error: Some(err),
                });
                cx.notify();
            }
        }
    }

    fn confirm_create_folder(&mut self, cx: &mut Context<Self>) {
        let Some(ModalKind::CreateFolder {
            pending_entries, ..
        }) = self.modal.clone()
        else {
            return;
        };
        let name = self.modal_input.read(cx).value().trim().to_owned();
        match self.favorites.create_folder(&name) {
            Ok(id) => {
                if let Some(entries) = pending_entries {
                    let _ = self.favorites.add_items(&id, entries);
                }
                if let Err(err) = self.persist_favorites() {
                    self.modal = Some(ModalKind::CreateFolder {
                        pending_entries: None,
                        error: Some(err),
                    });
                } else {
                    self.modal = None;
                    self.active_view = ActiveView::Favorites(id);
                    self.favorites_selection.clear();
                    self.set_status(format!("已创建收藏夹“{name}”"), StatusTone::Success, cx);
                }
            }
            Err(err) => {
                self.modal = Some(ModalKind::CreateFolder {
                    pending_entries,
                    error: Some(err),
                });
                cx.notify();
            }
        }
    }

    fn confirm_rename_folder(&mut self, cx: &mut Context<Self>) {
        let Some(ModalKind::RenameFolder { folder_id, .. }) = self.modal.clone() else {
            return;
        };
        let new_name = self.modal_input.read(cx).value().trim().to_owned();
        match self.favorites.rename_folder(&folder_id, &new_name) {
            Ok(()) => {
                if let Err(err) = self.persist_favorites() {
                    self.modal = Some(ModalKind::RenameFolder {
                        folder_id,
                        error: Some(err),
                    });
                } else {
                    self.modal = None;
                    self.set_status(format!("已重命名为“{new_name}”"), StatusTone::Success, cx);
                }
            }
            Err(err) => {
                self.modal = Some(ModalKind::RenameFolder {
                    folder_id,
                    error: Some(err),
                });
                cx.notify();
            }
        }
    }

    fn confirm_delete_folder(&mut self, cx: &mut Context<Self>) {
        let Some(ModalKind::DeleteFolder {
            folder_id,
            folder_name,
        }) = self.modal.clone()
        else {
            return;
        };
        if let Err(err) = self.favorites.delete_folder(&folder_id) {
            self.modal = None;
            self.set_status(err, StatusTone::Error, cx);
            return;
        }
        if let Err(err) = self.persist_favorites() {
            self.modal = None;
            self.set_status(err, StatusTone::Error, cx);
            return;
        }
        self.modal = None;
        if let ActiveView::Favorites(current_id) = &self.active_view
            && current_id == &folder_id
        {
            self.active_view = self
                .favorites
                .folders
                .first()
                .map(|f| ActiveView::Favorites(f.id.clone()))
                .unwrap_or(ActiveView::Search);
            self.favorites_selection.clear();
        }
        self.set_status(format!("已删除收藏夹“{folder_name}”"), StatusTone::Info, cx);
    }

    fn remove_favorites(&mut self, indices: Vec<usize>, cx: &mut Context<Self>) {
        let ActiveView::Favorites(folder_id) = self.active_view.clone() else {
            return;
        };
        if indices.is_empty() {
            self.set_status("请先选择要取消收藏的台词", StatusTone::Error, cx);
            return;
        }
        match self.favorites.remove_items_by_indices(&folder_id, &indices) {
            Ok(removed) => {
                let new_len = self
                    .favorites
                    .folder(&folder_id)
                    .map(|f| f.items.len())
                    .unwrap_or(0);
                self.favorites_selection.clear();
                self.favorites_selection.retain_in_bounds(new_len);
                match self.persist_favorites() {
                    Ok(()) => self.set_status(
                        format!("已取消收藏 {removed} 条台词"),
                        StatusTone::Success,
                        cx,
                    ),
                    Err(err) => self.set_status(err, StatusTone::Error, cx),
                }
            }
            Err(err) => self.set_status(err, StatusTone::Error, cx),
        }
    }

    fn drop_favorites_at(
        &mut self,
        payload: &FavoriteDragPayload,
        insert_before: usize,
        cx: &mut Context<Self>,
    ) {
        self.drag_insert_before = None;
        let ActiveView::Favorites(folder_id) = &self.active_view else {
            return;
        };
        if folder_id != &payload.folder_id {
            return;
        }
        match self
            .favorites
            .move_items_to_index(&payload.folder_id, &payload.indices, insert_before)
        {
            Ok(new_indices) => {
                let total = self
                    .favorites
                    .folder(&payload.folder_id)
                    .map(|f| f.items.len())
                    .unwrap_or(0);
                self.favorites_selection
                    .set_selected_indices(new_indices, total);
                match self.persist_favorites() {
                    Ok(()) => self.set_status("已拖动调整收藏夹内台词顺序", StatusTone::Success, cx),
                    Err(err) => self.set_status(err, StatusTone::Error, cx),
                }
            }
            Err(err) => self.set_status(err, StatusTone::Error, cx),
        }
    }

    fn sync_settings_inputs_from_config(&mut self, cx: &mut Context<Self>) {
        let c = &self.config;
        let registry = default_registry();
        let mut draft_game_options = BTreeMap::new();
        for adapter in registry.list() {
            let id = adapter.descriptor().id;
            draft_game_options.insert(id.to_owned(), c.game_options_for(adapter));
        }
        self.settings_draft = SettingsDraft {
            language: c.general.language,
            regex: c.general.regex,
            playback_auto: c.playback.auto,
            playback_transition: c.playback.transition,
            recording_transition: c.recording.transition,
            capture_cursor: c.recording.capture_cursor,
            game_options: draft_game_options,
        };
        let s = &self.settings_inputs;
        let pairs: [(&Entity<TextInput>, String); 21] = [
            (&s.game_path, c.general.game_path.clone()),
            (&s.playback_display, c.playback.display.to_string()),
            (&s.playback_transition_ms, c.playback.transition_ms.to_string()),
            (&s.recording_display, c.recording.display.to_string()),
            (&s.recording_fps, c.recording.fps.to_string()),
            (&s.post_line_wait_ms, c.recording.post_line_wait_ms.to_string()),
            (&s.recording_transition_ms, c.recording.transition_ms.to_string()),
            (&s.ffmpeg_path, c.recording.ffmpeg_path.clone()),
            (&s.capture_preset, c.encoding.capture_preset.clone()),
            (&s.capture_crf, c.encoding.capture_crf.to_string()),
            (&s.capture_gop, c.encoding.capture_gop.to_string()),
            (&s.export_preset, c.encoding.export_preset.clone()),
            (&s.export_crf, c.encoding.export_crf.to_string()),
            (&s.audio_bitrate_kbps, c.encoding.audio_bitrate_kbps.to_string()),
            (&s.startup_timeout_secs, c.runtime.startup_timeout_secs.to_string()),
            (&s.window_find_timeout_secs, c.runtime.window_find_timeout_secs.to_string()),
            (&s.first_frame_timeout_secs, c.runtime.first_frame_timeout_secs.to_string()),
            (&s.recorder_ready_timeout_ms, c.runtime.recorder_ready_timeout_ms.to_string()),
            (&s.window_settle_ms, c.runtime.window_settle_ms.to_string()),
            (&s.heartbeat_interval_ms, c.runtime.heartbeat_interval_ms.to_string()),
            (&s.ffmpeg_stats_period_ms, c.runtime.ffmpeg_stats_period_ms.to_string()),
        ];
        for (entity, val) in pairs {
            entity.update(cx, |input, cx| input.set_value(val, cx));
        }
        cx.notify();
    }

    fn build_config_from_settings(&self, cx: &App) -> Result<AppConfig, String> {
        let read = |e: &Entity<TextInput>| e.read(cx).value().trim().to_owned();
        let parse_u32 = |e: &Entity<TextInput>, label: &str| -> Result<u32, String> {
            read(e)
                .parse::<u32>()
                .map_err(|_| format!("{label} 必须是非负整数"))
        };
        let parse_u64 = |e: &Entity<TextInput>, label: &str| -> Result<u64, String> {
            read(e)
                .parse::<u64>()
                .map_err(|_| format!("{label} 必须是非负整数"))
        };

        let mut cfg = self.config.clone();
        cfg.general.language = self.settings_draft.language;
        cfg.general.regex = self.settings_draft.regex;
        cfg.general.adapter = self.current_adapter_id().unwrap_or("").to_owned();
        cfg.general.game_path = read(&self.settings_inputs.game_path);

        cfg.playback.auto = self.settings_draft.playback_auto;
        cfg.playback.transition = self.settings_draft.playback_transition;
        cfg.playback.transition_ms =
            parse_u32(&self.settings_inputs.playback_transition_ms, "播放转场耗时")?;
        cfg.playback.display = read(&self.settings_inputs.playback_display).parse()?;

        cfg.recording.display = read(&self.settings_inputs.recording_display).parse()?;
        cfg.recording.fps = parse_u32(&self.settings_inputs.recording_fps, "录制帧率")?;
        cfg.recording.post_line_wait_ms =
            parse_u32(&self.settings_inputs.post_line_wait_ms, "句尾留白")?;
        cfg.recording.transition = self.settings_draft.recording_transition;
        cfg.recording.transition_ms =
            parse_u32(&self.settings_inputs.recording_transition_ms, "录制转场耗时")?;
        cfg.recording.capture_cursor = self.settings_draft.capture_cursor;
        cfg.recording.ffmpeg_path = read(&self.settings_inputs.ffmpeg_path);

        cfg.encoding.capture_preset = read(&self.settings_inputs.capture_preset);
        cfg.encoding.capture_crf = parse_u32(&self.settings_inputs.capture_crf, "采集 CRF")?;
        cfg.encoding.capture_gop = parse_u32(&self.settings_inputs.capture_gop, "采集 GOP")?;
        cfg.encoding.export_preset = read(&self.settings_inputs.export_preset);
        cfg.encoding.export_crf = parse_u32(&self.settings_inputs.export_crf, "导出 CRF")?;
        cfg.encoding.audio_bitrate_kbps =
            parse_u32(&self.settings_inputs.audio_bitrate_kbps, "音频码率")?;

        cfg.runtime.startup_timeout_secs =
            parse_u64(&self.settings_inputs.startup_timeout_secs, "启动超时")?;
        cfg.runtime.window_find_timeout_secs =
            parse_u64(&self.settings_inputs.window_find_timeout_secs, "窗口探测超时")?;
        cfg.runtime.first_frame_timeout_secs =
            parse_u64(&self.settings_inputs.first_frame_timeout_secs, "首帧超时")?;
        cfg.runtime.recorder_ready_timeout_ms =
            parse_u32(&self.settings_inputs.recorder_ready_timeout_ms, "握手超时")?;
        cfg.runtime.window_settle_ms =
            parse_u32(&self.settings_inputs.window_settle_ms, "切窗稳定等待")?;
        cfg.runtime.heartbeat_interval_ms =
            parse_u32(&self.settings_inputs.heartbeat_interval_ms, "心跳刷新间隔")?;
        cfg.runtime.ffmpeg_stats_period_ms =
            parse_u32(&self.settings_inputs.ffmpeg_stats_period_ms, "ffmpeg 进度周期")?;

        let registry = default_registry();
        for adapter in registry.list() {
            if adapter.runtime_options().is_empty() {
                continue;
            }
            let id = adapter.descriptor().id;
            if let Some(opts) = self.settings_draft.game_options.get(id) {
                adapter.validate_runtime_options(opts)?;
                cfg.set_game_options(id, opts.clone());
            }
        }

        cfg.validate()?;
        Ok(cfg)
    }

    fn save_settings(&mut self, cx: &mut Context<Self>) {
        let Some(path) = self.config_path.clone() else {
            self.set_status("未确定配置文件路径，无法保存", StatusTone::Error, cx);
            return;
        };
        match self.build_config_from_settings(cx) {
            Ok(cfg) => {
                if let Err(err) = cfg.save(&path) {
                    self.set_status(format!("保存配置失败：{err}"), StatusTone::Error, cx);
                    return;
                }
                self.config = cfg.clone();
                self.search_language = cfg.general.language;
                self.search_regex = cfg.general.regex;
                self.auto_mode = cfg.playback.auto;
                let registry = default_registry();
                for adapter in registry.list() {
                    let id = adapter.descriptor().id;
                    self.game_options
                        .insert(id.to_owned(), cfg.game_options_for(adapter));
                }
                self.set_status(
                    format!("配置已保存至 {}", path.display()),
                    StatusTone::Success,
                    cx,
                );
            }
            Err(err) => self.set_status(err, StatusTone::Error, cx),
        }
    }

    fn reload_settings(&mut self, cx: &mut Context<Self>) {
        let Some(path) = self.config_path.as_ref() else {
            return;
        };
        match AppConfig::load_or_default(path) {
            Ok(cfg) => {
                self.search_language = cfg.general.language;
                self.search_regex = cfg.general.regex;
                self.auto_mode = cfg.playback.auto;
                let registry = default_registry();
                for adapter in registry.list() {
                    let id = adapter.descriptor().id;
                    self.game_options
                        .insert(id.to_owned(), cfg.game_options_for(adapter));
                }
                self.config = cfg;
                self.sync_settings_inputs_from_config(cx);
                self.set_status("已重新加载配置文件", StatusTone::Success, cx);
            }
            Err(err) => self.set_status(err.to_string(), StatusTone::Error, cx),
        }
    }

    fn reset_settings(&mut self, cx: &mut Context<Self>) {
        self.config = AppConfig::default();
        self.sync_settings_inputs_from_config(cx);
        self.set_status("已恢复默认配置（点击“保存配置”写入文件）", StatusTone::Info, cx);
    }

    fn render_sidebar(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let is_search = matches!(self.active_view, ActiveView::Search);
        let is_settings = matches!(self.active_view, ActiveView::Settings);
        let active_fav = match &self.active_view {
            ActiveView::Favorites(id) => Some(id.clone()),
            _ => None,
        };
        let adapter_name = self.current_adapter_name().to_owned();
        let adapter_engine = self
            .adapters
            .get(self.selected_adapter_idx)
            .map(|a| a.engine.clone())
            .unwrap_or_default();

        div()
            .w(px(240.))
            .flex_shrink_0()
            .h_full()
            .bg(rgb(theme::BG_SIDEBAR))
            .border_r_1()
            .border_color(rgb(theme::BORDER_DEFAULT))
            .flex()
            .flex_col()
            .p_3()
            .gap_3()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .pb_2()
                    .border_b_1()
                    .border_color(rgb(theme::BORDER_DEFAULT))
                    .child(
                        div()
                            .text_base()
                            .font_weight(gpui::FontWeight::BOLD)
                            .text_color(rgb(theme::TEXT_PRIMARY))
                            .child("GalClipper"),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(theme::TEXT_SECONDARY))
                            .child(format!("{adapter_name} · {adapter_engine}")),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .text_xs()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(rgb(theme::TEXT_SECONDARY))
                            .child("游戏"),
                    )
                    .children(self.adapters.iter().enumerate().map(|(idx, info)| {
                        let active = idx == self.selected_adapter_idx;
                        let is_planned =
                            matches!(info.capabilities.status, AdapterStatus::Planned { .. });
                        div()
                            .id(SharedString::from(format!("sidebar-game-{}", info.id)))
                            .w_full()
                            .px_2p5()
                            .py_1p5()
                            .rounded_md()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .cursor_pointer()
                            .text_xs()
                            .when(active, |this| {
                                this.bg(rgb(theme::BG_ROW_SELECTED))
                                    .text_color(rgb(0xffffff))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                            })
                            .when(!active, |this| {
                                this.text_color(rgb(theme::TEXT_PRIMARY))
                                    .hover(|s| s.bg(rgb(theme::BG_ROW_HOVER)))
                            })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.select_adapter(idx, cx);
                            }))
                            .child(div().flex_1().truncate().child(info.display_name.clone()))
                            .when(is_planned, |this| {
                                this.child(
                                    div()
                                        .px_1p5()
                                        .py_0p5()
                                        .rounded(px(8.))
                                        .bg(rgb(theme::BG_SURFACE))
                                        .text_xs()
                                        .text_color(rgb(theme::TEXT_MUTED))
                                        .child("TODO"),
                                )
                            })
                    })),
            )
            .child(theme::separator_h())
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(self.sidebar_nav_item(
                        "nav-search",
                        "台词搜索",
                        is_search,
                        None,
                        cx.listener(|this, _, _, cx| {
                            this.active_view = ActiveView::Search;
                            this.drag_insert_before = None;
                            cx.notify();
                        }),
                    ))
                    .child(self.sidebar_nav_item(
                        "nav-settings",
                        "参数设置",
                        is_settings,
                        None,
                        cx.listener(|this, _, _, cx| {
                            this.active_view = ActiveView::Settings;
                            this.drag_insert_before = None;
                            cx.notify();
                        }),
                    )),
            )
            .child(theme::separator_h())
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_xs()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(rgb(theme::TEXT_SECONDARY))
                            .child("收藏夹"),
                    )
                    .child(
                        theme::pill_button("btn-new-folder", "+ 新建", false, false).on_click(
                            cx.listener(|this, _, window, cx| {
                                this.open_create_folder_modal(None, window, cx);
                            }),
                        ),
                    ),
            )
            .child(
                div()
                    .id("sidebar-folders")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .when(self.favorites.folders.is_empty(), |this| {
                        this.child(
                            div()
                                .p_2()
                                .text_xs()
                                .text_color(rgb(theme::TEXT_MUTED))
                                .child("暂无收藏夹，点击右上角 + 新建"),
                        )
                    })
                    .children(self.favorites.folders.iter().map(|folder| {
                        let folder_id = folder.id.clone();
                        let count = folder.items.len();
                        let active = active_fav.as_deref() == Some(folder.id.as_str());
                        self.sidebar_nav_item(
                            SharedString::from(format!("nav-fav-{}", folder.id)),
                            folder.name.clone(),
                            active,
                            Some(count),
                            cx.listener(move |this, _, _, cx| {
                                this.active_view = ActiveView::Favorites(folder_id.clone());
                                this.favorites_selection.clear();
                                this.drag_insert_before = None;
                                cx.notify();
                            }),
                        )
                    })),
            )
    }

    fn sidebar_nav_item(
        &self,
        id: impl Into<gpui::ElementId>,
        label: impl Into<SharedString>,
        active: bool,
        count: Option<usize>,
        on_click: impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static,
    ) -> AnyElement {
        div()
            .id(id)
            .w_full()
            .px_2p5()
            .py_1p5()
            .rounded_md()
            .flex()
            .items_center()
            .justify_between()
            .gap_2()
            .cursor_pointer()
            .text_xs()
            .when(active, |this| {
                this.bg(rgb(theme::BG_ROW_SELECTED))
                    .text_color(rgb(0xffffff))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
            })
            .when(!active, |this| {
                this.text_color(rgb(theme::TEXT_PRIMARY))
                    .hover(|s| s.bg(rgb(theme::BG_ROW_HOVER)))
            })
            .on_click(on_click)
            .child(div().flex_1().truncate().child(label.into()))
            .when_some(count, |this, n| {
                this.child(
                    div()
                        .px_1p5()
                        .py_0p5()
                        .rounded(px(10.))
                        .bg(rgb(theme::BG_SURFACE))
                        .text_xs()
                        .text_color(rgb(theme::TEXT_SECONDARY))
                        .child(n.to_string()),
                )
            })
            .into_any_element()
    }

    fn render_search_header(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let supported_langs: Vec<Language> = self
            .current_adapter()
            .map(|a| a.capabilities.supported_languages.to_vec())
            .unwrap_or_else(|| vec![Language::Japanese]);

        div()
            .w_full()
            .bg(rgb(theme::BG_SURFACE_ALT))
            .border_b_1()
            .border_color(rgb(theme::BORDER_DEFAULT))
            .p_3()
            .flex()
            .flex_col()
            .gap_2p5()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(div().w(px(210.)).child(self.speaker_input.clone()))
                    .child(div().flex_1().child(self.keyword_input.clone()))
                    .child(
                        theme::action_button(
                            "btn-search",
                            "搜索",
                            theme::ACCENT_BLUE,
                            theme::ACCENT_BLUE,
                            0xffffff,
                            false,
                        )
                        .on_click(cx.listener(|this, _, _, cx| this.run_search(cx))),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1p5()
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(rgb(theme::TEXT_SECONDARY))
                                    .child("搜索语言："),
                            )
                            .children(supported_langs.into_iter().map(|lang| {
                                theme::pill_button(
                                    SharedString::from(format!("search-lang-{}", lang.as_str())),
                                    language_label(lang),
                                    self.search_language == lang,
                                    false,
                                )
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.search_language = lang;
                                    cx.notify();
                                }))
                            })),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                theme::pill_button(
                                    "btn-toggle-regex",
                                    if self.search_regex {
                                        "正则匹配：开"
                                    } else {
                                        "正则匹配：关"
                                    },
                                    self.search_regex,
                                    false,
                                )
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.search_regex = !this.search_regex;
                                    cx.notify();
                                })),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(rgb(theme::TEXT_MUTED))
                                    .child("单语言匹配（不跨语言）"),
                            ),
                    ),
            )
    }

    fn render_favorite_header(&mut self, folder_id: &str, cx: &mut Context<Self>) -> impl IntoElement {
        let folder = self.favorites.folder(folder_id).cloned();
        let name = folder
            .as_ref()
            .map(|f| f.name.clone())
            .unwrap_or_else(|| "未知收藏夹".into());
        let count = folder.as_ref().map(|f| f.items.len()).unwrap_or(0);
        let fid_rename = folder_id.to_owned();
        let fid_delete = folder_id.to_owned();
        let name_rename = name.clone();
        let name_delete = name.clone();

        div()
            .w_full()
            .bg(rgb(theme::BG_SURFACE_ALT))
            .border_b_1()
            .border_color(rgb(theme::BORDER_DEFAULT))
            .px_4()
            .py_3()
            .flex()
            .items_center()
            .justify_between()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2p5()
                    .child(
                        div()
                            .text_base()
                            .font_weight(gpui::FontWeight::BOLD)
                            .text_color(rgb(theme::TEXT_PRIMARY))
                            .child(format!("★ {name}")),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(theme::TEXT_SECONDARY))
                            .child(format!("共 {count} 条收藏台词（双击快速播放，拖动行可调整顺序，支持多选播放与录制）")),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        theme::pill_button("btn-rename-folder", "重命名", false, folder.is_none())
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.open_rename_folder_modal(
                                    fid_rename.clone(),
                                    name_rename.clone(),
                                    window,
                                    cx,
                                );
                            })),
                    )
                    .child(
                        theme::action_button(
                            "btn-delete-folder",
                            "删除收藏夹",
                            theme::BG_SURFACE,
                            theme::ACCENT_RED,
                            theme::ACCENT_RED,
                            folder.is_none(),
                        )
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.modal = Some(ModalKind::DeleteFolder {
                                folder_id: fid_delete.clone(),
                                folder_name: name_delete.clone(),
                            });
                            cx.notify();
                            let _ = window;
                        })),
                    ),
            )
    }

    fn render_action_toolbar(&mut self, rows_len: usize, cx: &mut Context<Self>) -> impl IntoElement {
        let selected_count = self.active_selection().len();
        let is_search = matches!(self.active_view, ActiveView::Search);
        let is_fav = matches!(self.active_view, ActiveView::Favorites(_));
        let busy = self.is_busy;
        let has_selected = selected_count > 0;

        let primary_label = if busy {
            "任务执行中...".to_owned()
        } else if self.record_enabled {
            format!("⏺ 录制选中 ({selected_count})")
        } else {
            format!("▶ 播放选中 ({selected_count})")
        };

        div()
            .w_full()
            .bg(rgb(theme::BG_SIDEBAR))
            .border_b_1()
            .border_color(rgb(theme::BORDER_DEFAULT))
            .px_3()
            .py_2()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1p5()
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(rgb(theme::TEXT_SECONDARY))
                                    .child(format!("已选 {selected_count}/{rows_len}")),
                            )
                            .child(
                                theme::pill_button("btn-sel-all", "全选", false, rows_len == 0)
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.active_selection_mut().select_all(rows_len);
                                        cx.notify();
                                    })),
                            )
                            .child(
                                theme::pill_button("btn-sel-clear", "清空", false, !has_selected)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.active_selection_mut().clear();
                                        cx.notify();
                                    })),
                            )
                            .when(is_search, |this| {
                                this.child(
                                    theme::pill_button(
                                        "btn-fav-selected",
                                        "★ 收藏选中",
                                        false,
                                        !has_selected,
                                    )
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        let rows = this.current_rows();
                                        let now = current_unix_ms();
                                        let entries: Vec<_> = this
                                            .active_selection()
                                            .selected_indices()
                                            .into_iter()
                                            .filter_map(|i| rows.get(i))
                                            .map(|r| r.to_favorite_entry(now))
                                            .collect();
                                        this.open_pick_favorite_modal(entries, window, cx);
                                    })),
                                )
                            })
                            .when(is_fav, |this| {
                                this.child(
                                    theme::pill_button(
                                        "btn-copy-fav-selected",
                                        "★ 编辑/复制到收藏夹",
                                        false,
                                        !has_selected,
                                    )
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        let rows = this.current_rows();
                                        let now = current_unix_ms();
                                        let entries: Vec<_> = this
                                            .active_selection()
                                            .selected_indices()
                                            .into_iter()
                                            .filter_map(|i| rows.get(i))
                                            .map(|r| r.to_favorite_entry(now))
                                            .collect();
                                        this.open_pick_favorite_modal(entries, window, cx);
                                    })),
                                )
                                .child(
                                    theme::pill_button(
                                        "btn-unfav-selected",
                                        "✕ 取消收藏选中",
                                        false,
                                        !has_selected,
                                    )
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        let indices = this.favorites_selection.selected_indices();
                                        this.remove_favorites(indices, cx);
                                    })),
                                )
                            }),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                theme::pill_button(
                                    "btn-toggle-auto",
                                    if self.auto_mode { "AUTO：开" } else { "AUTO：关" },
                                    self.auto_mode,
                                    self.record_enabled,
                                )
                                .on_click(cx.listener(|this, _, _, cx| {
                                    if !this.record_enabled {
                                        this.auto_mode = !this.auto_mode;
                                        cx.notify();
                                    }
                                })),
                            )
                            .child(
                                theme::pill_button(
                                    "btn-toggle-record",
                                    if self.record_enabled {
                                        "⏺ 录制导出：开"
                                    } else {
                                        "⏺ 录制导出：关"
                                    },
                                    self.record_enabled,
                                    false,
                                )
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.record_enabled = !this.record_enabled;
                                    cx.notify();
                                })),
                            )
                            .child(
                                theme::action_button(
                                    "btn-run-selected",
                                    primary_label,
                                    if self.record_enabled {
                                        theme::ACCENT_RED
                                    } else {
                                        theme::ACCENT_BLUE
                                    },
                                    if self.record_enabled {
                                        theme::ACCENT_RED
                                    } else {
                                        theme::ACCENT_BLUE
                                    },
                                    0xffffff,
                                    busy || !has_selected,
                                )
                                .on_click(cx.listener(|this, _, _, cx| {
                                    if !this.is_busy && !this.active_selection().is_empty() {
                                        this.play_selected(this.record_enabled, cx);
                                    }
                                })),
                            ),
                    ),
            )
            .when_some(
                {
                    let adapter = self.current_adapter().cloned();
                    adapter.and_then(|info| {
                        let current_vals = self
                            .game_options
                            .get(&info.id)
                            .cloned()
                            .unwrap_or_default();
                        let visible_specs: Vec<&GameOptionSpec> = info
                            .runtime_options
                            .iter()
                            .filter(|spec| {
                                spec.show_in_toolbar && option_is_visible(spec, &current_vals)
                            })
                            .collect();
                        if visible_specs.is_empty() {
                            return None;
                        }
                        let mut controls: Vec<AnyElement> = Vec::with_capacity(visible_specs.len());
                        for spec in visible_specs {
                            let adapter_id = info.id.clone();
                            let opt_key = spec.key;
                            let current_val = current_vals
                                .get(opt_key)
                                .cloned()
                                .unwrap_or_else(|| spec.default_value());
                            match spec.kind {
                                GameOptionKind::Bool { .. } => {
                                    let is_on = current_val == "true";
                                    let next_val = if is_on { "false" } else { "true" };
                                    controls.push(
                                        theme::pill_button(
                                            SharedString::from(format!(
                                                "tb-gopt-{}-{opt_key}",
                                                adapter_id
                                            )),
                                            SharedString::from(format!(
                                                "{}：{}",
                                                spec.label,
                                                if is_on { "开" } else { "关" }
                                            )),
                                            is_on,
                                            false,
                                        )
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.game_options
                                                .entry(adapter_id.clone())
                                                .or_default()
                                                .insert(opt_key.to_owned(), next_val.to_owned());
                                            cx.notify();
                                        }))
                                        .into_any_element(),
                                    );
                                }
                                GameOptionKind::Choice { choices, .. } => {
                                    controls.push(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap_1p5()
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .text_color(rgb(theme::TEXT_SECONDARY))
                                                    .child(format!("{}：", spec.label)),
                                            )
                                            .children(choices.iter().map(|choice| {
                                                let adapter_id = adapter_id.clone();
                                                let choice_val = choice.value;
                                                theme::pill_button(
                                                    SharedString::from(format!(
                                                        "tb-gopt-{}-{opt_key}-{choice_val}",
                                                        adapter_id
                                                    )),
                                                    choice.label,
                                                    current_val == choice_val,
                                                    false,
                                                )
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.game_options
                                                        .entry(adapter_id.clone())
                                                        .or_default()
                                                        .insert(
                                                            opt_key.to_owned(),
                                                            choice_val.to_owned(),
                                                        );
                                                    cx.notify();
                                                }))
                                            }))
                                            .into_any_element(),
                                    );
                                }
                            }
                        }
                        Some(
                            div()
                                .flex()
                                .flex_wrap()
                                .items_center()
                                .gap_2()
                                .children(controls),
                        )
                    })
                },
                |this, bar| this.child(bar),
            )
            .when(self.record_enabled, |this| {
                this.child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(
                            div()
                                .text_xs()
                                .text_color(rgb(theme::TEXT_SECONDARY))
                                .child("视频输出文件夹："),
                        )
                        .child(div().flex_1().child(self.record_dir_input.clone()))
                        .child(
                            theme::pill_button("btn-browse-record-dir", "选择文件夹...", false, false)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    let target = this.record_dir_input.clone();
                                    this.prompt_folder_into_input(
                                        target,
                                        "选择录制视频输出文件夹",
                                        cx,
                                    );
                                })),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(rgb(theme::TEXT_MUTED))
                                .child(format!(
                                    "{} · {}fps",
                                    self.config.recording.display, self.config.recording.fps
                                )),
                        ),
                )
            })
    }

    fn render_table(&mut self, rows: Vec<DialogueRow>, cx: &mut Context<Self>) -> impl IntoElement {
        let show_lang = matches!(self.active_view, ActiveView::Favorites(_));
        let total = rows.len();
        let all_selected = self.active_selection().is_all_selected(total);

        let rows_for_list = rows.clone();
        let focused_row = self.active_selection().focused().and_then(|i| rows.get(i).cloned());

        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .overflow_hidden()
            .child(
                div()
                    .w_full()
                    .h(px(32.))
                    .px_3()
                    .bg(rgb(theme::BG_SURFACE))
                    .border_b_1()
                    .border_color(rgb(theme::BORDER_DEFAULT))
                    .flex()
                    .items_center()
                    .gap_2()
                    .text_xs()
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(rgb(theme::TEXT_SECONDARY))
                    .when(show_lang, |this| this.child(div().w(px(16.))))
                    .child(
                        div()
                            .id("header-checkbox")
                            .w(px(28.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if total > 0 {
                                    if this.active_selection().is_all_selected(total) {
                                        this.active_selection_mut().clear();
                                    } else {
                                        this.active_selection_mut().select_all(total);
                                    }
                                    cx.notify();
                                }
                            }))
                            .child(theme::checkbox_box(all_selected)),
                    )
                    .child(div().w(px(46.)).child("#"))
                    .child(div().w(px(96.)).child("角色"))
                    .child(div().flex_1().child("台词正文（双击任意行快速播放）"))
                    .when(show_lang, |this| this.child(div().w(px(64.)).child("语言")))
                    .child(div().w(px(230.)).child("脚本位置"))
                    .child(div().w(px(96.)).text_right().child("操作")),
            )
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .overflow_hidden()
                    .when(show_lang, |this| {
                        this.on_drag_move::<FavoriteDragPayload>(cx.listener(
                            move |this, ev: &DragMoveEvent<FavoriteDragPayload>, _window, cx| {
                                if total > 0 && ev.bounds.contains(&ev.event.position) {
                                    let edge = px(28.);
                                    let step = px(18.);
                                    let scroll_state = this.table_scroll_handle.0.borrow();
                                    let base = &scroll_state.base_handle;
                                    let offset = base.offset();
                                    let max_h = base.max_offset().height;
                                    if ev.event.position.y < ev.bounds.top() + edge && offset.y < px(0.) {
                                        let new_y = (offset.y + step).min(px(0.));
                                        base.set_offset(point(offset.x, new_y));
                                        cx.notify();
                                    } else if ev.event.position.y > ev.bounds.bottom() - edge
                                        && offset.y > -max_h
                                    {
                                        let new_y = (offset.y - step).max(-max_h);
                                        base.set_offset(point(offset.x, new_y));
                                        cx.notify();
                                    }
                                }
                            },
                        ))
                        .on_drop::<FavoriteDragPayload>(cx.listener(
                            move |this, payload: &FavoriteDragPayload, _window, cx| {
                                let target = this.drag_insert_before.unwrap_or(total);
                                this.drop_favorites_at(payload, target, cx);
                            },
                        ))
                    })
                    .when(total == 0, |this| {
                        this.flex().items_center().justify_center().child(
                            div()
                                .text_sm()
                                .text_color(rgb(theme::TEXT_MUTED))
                                .child(if matches!(self.active_view, ActiveView::Search) {
                                    "上方输入角色名和关键词开始搜索"
                                } else {
                                    "当前收藏夹为空，可在搜索结果中点击 ★ 收藏台词"
                                }),
                        )
                    })
                    .when(total > 0, |this| {
                        this.child(
                            uniform_list(
                                "dialogue-table-list",
                                total,
                                cx.processor(move |this, range: Range<usize>, _window, cx| {
                                    let active_fav_folder_id = match &this.active_view {
                                        ActiveView::Favorites(id) => Some(id.clone()),
                                        _ => None,
                                    };
                                    let is_fav_view = active_fav_folder_id.is_some();
                                    range
                                        .map(|idx| {
                                            let row = &rows_for_list[idx];
                                            let selected = this.active_selection().is_selected(idx);
                                            let fav_count = this
                                                .favorites
                                                .folders_containing(
                                                    &row.adapter_id,
                                                    &row.position,
                                                    row.language,
                                                )
                                                .len();
                                            let star_label = match fav_count {
                                                0 => "☆".to_owned(),
                                                1 => "★".to_owned(),
                                                n => format!("★{n}"),
                                            };
                                            let starred = fav_count > 0;
                                            let row_for_dbl = row.clone();
                                            let row_for_play = row.clone();
                                            let row_for_fav = row.clone();
                                            let drop_top =
                                                is_fav_view && this.drag_insert_before == Some(idx);
                                            let drop_bottom = is_fav_view
                                                && idx + 1 == total
                                                && this.drag_insert_before == Some(total);

                                            let row_div = div()
                                                .id(("row", idx))
                                                .w_full()
                                                .h(px(34.))
                                                .px_3()
                                                .border_b_1()
                                                .border_color(rgb(0x1e2330))
                                                .flex()
                                                .items_center()
                                                .gap_2()
                                                .text_xs()
                                                .cursor_pointer()
                                                .when(selected, |d| d.bg(rgb(theme::BG_ROW_SELECTED)))
                                                .when(!selected, |d| {
                                                    d.bg(rgb(if idx % 2 == 0 {
                                                        theme::BG_APP
                                                    } else {
                                                        theme::BG_SURFACE_ALT
                                                    }))
                                                    .hover(|s| s.bg(rgb(theme::BG_ROW_HOVER)))
                                                })
                                                .when(drop_top, |d| {
                                                    d.border_t_2()
                                                        .border_color(rgb(theme::ACCENT_BLUE))
                                                })
                                                .when(drop_bottom, |d| {
                                                    d.border_b_2()
                                                        .border_color(rgb(theme::ACCENT_BLUE))
                                                })
                                                .on_mouse_down(
                                                    MouseButton::Left,
                                                    cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                                                        if ev.click_count >= 2 {
                                                            this.active_selection_mut()
                                                                .click_row(idx, false, false, total);
                                                            this.launch_rows(
                                                                vec![row_for_dbl.clone()],
                                                                false,
                                                                true,
                                                                cx,
                                                            );
                                                        } else if is_fav_view
                                                            && !ev.modifiers.control
                                                            && !ev.modifiers.shift
                                                            && this.favorites_selection.is_selected(idx)
                                                            && this.favorites_selection.len() > 1
                                                        {
                                                            // Preserve multi-selection when pressing to drag multiple rows.
                                                        } else {
                                                            this.active_selection_mut().click_row(
                                                                idx,
                                                                ev.modifiers.control,
                                                                ev.modifiers.shift,
                                                                total,
                                                            );
                                                            cx.notify();
                                                        }
                                                    }),
                                                )
                                                .when(is_fav_view, |d| {
                                                    d.on_click(cx.listener(
                                                        move |this, ev: &ClickEvent, _, cx| {
                                                            if !ev.modifiers().control
                                                                && !ev.modifiers().shift
                                                                && this.favorites_selection.is_selected(idx)
                                                                && this.favorites_selection.len() > 1
                                                            {
                                                                this.favorites_selection.click_row(
                                                                    idx, false, false, total,
                                                                );
                                                                cx.notify();
                                                            }
                                                        },
                                                    ))
                                                });

                                            let row_div = if let Some(folder_id) = active_fav_folder_id.clone() {
                                                let drag_indices = if selected && this.favorites_selection.len() > 1 {
                                                    this.favorites_selection.selected_indices()
                                                } else {
                                                    vec![idx]
                                                };
                                                let drag_label = if drag_indices.len() > 1 {
                                                    SharedString::from(format!(
                                                        "↕ 移动 {} 条收藏台词",
                                                        drag_indices.len()
                                                    ))
                                                } else {
                                                    let snippet: String =
                                                        row.text.chars().take(24).collect();
                                                    let suffix = if row.text.chars().count() > 24 {
                                                        "..."
                                                    } else {
                                                        ""
                                                    };
                                                    SharedString::from(format!(
                                                        "↕ [{}] {}{}",
                                                        row.speaker, snippet, suffix
                                                    ))
                                                };
                                                row_div
                                                    .on_drag(
                                                        FavoriteDragPayload {
                                                            folder_id,
                                                            indices: drag_indices,
                                                            label: drag_label,
                                                        },
                                                        |payload, _offset, _window, cx| {
                                                            cx.new(|_| FavoriteDragPreview {
                                                                label: payload.label.clone(),
                                                            })
                                                        },
                                                    )
                                                    .on_drag_move::<FavoriteDragPayload>(cx.listener(
                                                        move |this, ev: &DragMoveEvent<FavoriteDragPayload>, _window, cx| {
                                                            if ev.bounds.contains(&ev.event.position) {
                                                                let insert_before =
                                                                    if ev.event.position.y < ev.bounds.center().y {
                                                                        idx
                                                                    } else {
                                                                        idx + 1
                                                                    };
                                                                if this.drag_insert_before != Some(insert_before) {
                                                                    this.drag_insert_before = Some(insert_before);
                                                                    cx.notify();
                                                                }
                                                            }
                                                        },
                                                    ))
                                                    .on_drop::<FavoriteDragPayload>(cx.listener(
                                                        move |this, payload: &FavoriteDragPayload, _window, cx| {
                                                            let target = this.drag_insert_before.unwrap_or(idx);
                                                            this.drop_favorites_at(payload, target, cx);
                                                        },
                                                    ))
                                            } else {
                                                row_div
                                            };

                                            row_div
                                                .when(is_fav_view, |d| {
                                                    d.child(
                                                        div()
                                                            .w(px(16.))
                                                            .cursor_grab()
                                                            .text_color(rgb(theme::TEXT_MUTED))
                                                            .child("⋮⋮"),
                                                    )
                                                })
                                                .child(
                                                    div()
                                                        .id(("row-chk", idx))
                                                        .w(px(28.))
                                                        .h_full()
                                                        .flex()
                                                        .items_center()
                                                        .justify_center()
                                                        .on_mouse_down(
                                                            MouseButton::Left,
                                                            |_, _, cx| cx.stop_propagation(),
                                                        )
                                                        .on_click(cx.listener(move |this, _, _, cx| {
                                                            this.active_selection_mut()
                                                                .toggle_checkbox(idx, total);
                                                            cx.notify();
                                                        }))
                                                        .child(theme::checkbox_box(selected)),
                                                )
                                                .child(
                                                    div()
                                                        .w(px(46.))
                                                        .text_color(rgb(theme::TEXT_MUTED))
                                                        .child(format!("{}", idx + 1)),
                                                )
                                                .child(
                                                    div()
                                                        .w(px(96.))
                                                        .truncate()
                                                        .font_weight(gpui::FontWeight::MEDIUM)
                                                        .text_color(rgb(theme::TEXT_PRIMARY))
                                                        .child(row.speaker.clone()),
                                                )
                                                .child(
                                                    div()
                                                        .flex_1()
                                                        .min_w_0()
                                                        .truncate()
                                                        .text_color(rgb(theme::TEXT_PRIMARY))
                                                        .child(row.text.clone()),
                                                )
                                                .when(is_fav_view, |d| {
                                                    d.child(
                                                        div()
                                                            .w(px(64.))
                                                            .text_color(rgb(theme::TEXT_SECONDARY))
                                                            .child(row.language.as_str()),
                                                    )
                                                })
                                                .child(
                                                    div()
                                                        .w(px(230.))
                                                        .truncate()
                                                        .text_color(rgb(theme::TEXT_SECONDARY))
                                                        .child(row.position_label.clone()),
                                                )
                                                .child(
                                                    div()
                                                        .w(px(96.))
                                                        .flex()
                                                        .items_center()
                                                        .justify_end()
                                                        .gap_1()
                                                        .child(
                                                            div()
                                                                .id(("row-play", idx))
                                                                .px_1p5()
                                                                .py_0p5()
                                                                .rounded(px(4.))
                                                                .bg(rgb(theme::BG_SURFACE))
                                                                .hover(|s| {
                                                                    s.bg(rgb(theme::ACCENT_BLUE))
                                                                        .text_color(rgb(0xffffff))
                                                                })
                                                                .text_color(rgb(theme::TEXT_PRIMARY))
                                                                .child("▶")
                                                                .on_mouse_down(
                                                                    MouseButton::Left,
                                                                    |_, _, cx| cx.stop_propagation(),
                                                                )
                                                                .on_click(cx.listener(
                                                                    move |this, _, _, cx| {
                                                                        this.launch_rows(
                                                                            vec![row_for_play.clone()],
                                                                            false,
                                                                            true,
                                                                            cx,
                                                                        );
                                                                    },
                                                                )),
                                                        )
                                                        .child(
                                                            div()
                                                                .id(("row-star", idx))
                                                                .px_1p5()
                                                                .py_0p5()
                                                                .rounded(px(4.))
                                                                .bg(rgb(theme::BG_SURFACE))
                                                                .hover(|s| {
                                                                    s.bg(rgb(theme::BG_ROW_HOVER))
                                                                })
                                                                .text_color(rgb(if starred {
                                                                    theme::ACCENT_GOLD
                                                                } else {
                                                                    theme::TEXT_SECONDARY
                                                                }))
                                                                .child(star_label)
                                                                .on_mouse_down(
                                                                    MouseButton::Left,
                                                                    |_, _, cx| cx.stop_propagation(),
                                                                )
                                                                .on_click(cx.listener(
                                                                    move |this, _, window, cx| {
                                                                        let entry = row_for_fav
                                                                            .to_favorite_entry(
                                                                                current_unix_ms(),
                                                                            );
                                                                        this.open_pick_favorite_modal(
                                                                            vec![entry],
                                                                            window,
                                                                            cx,
                                                                        );
                                                                    },
                                                                )),
                                                        )
                                                        .when(is_fav_view, |d| {
                                                            d.child(
                                                                div()
                                                                    .id(("row-remove", idx))
                                                                    .px_1p5()
                                                                    .py_0p5()
                                                                    .rounded(px(4.))
                                                                    .bg(rgb(theme::BG_SURFACE))
                                                                    .hover(|s| {
                                                                        s.bg(rgb(theme::ACCENT_RED))
                                                                            .text_color(rgb(0xffffff))
                                                                    })
                                                                    .text_color(rgb(
                                                                        theme::TEXT_SECONDARY,
                                                                    ))
                                                                    .child("✕")
                                                                    .on_mouse_down(
                                                                        MouseButton::Left,
                                                                        |_, _, cx| {
                                                                            cx.stop_propagation();
                                                                        },
                                                                    )
                                                                    .on_click(cx.listener(
                                                                        move |this, _, _, cx| {
                                                                            this.remove_favorites(
                                                                                vec![idx],
                                                                                cx,
                                                                            );
                                                                        },
                                                                    )),
                                                            )
                                                        }),
                                                )
                                        })
                                        .collect::<Vec<_>>()
                                }),
                            )
                            .size_full()
                            .track_scroll(self.table_scroll_handle.clone()),
                        )
                    }),
            )
            .when_some(focused_row, |this, row| {
                this.child(
                    div()
                        .w_full()
                        .px_3()
                        .py_1p5()
                        .bg(rgb(theme::BG_SURFACE_ALT))
                        .border_t_1()
                        .border_color(rgb(theme::BORDER_DEFAULT))
                        .flex()
                        .items_center()
                        .gap_2()
                        .text_xs()
                        .child(
                            div()
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(rgb(theme::ACCENT_BLUE))
                                .child(format!("[{}]", row.speaker)),
                        )
                        .child(
                            div()
                                .flex_1()
                                .text_color(rgb(theme::TEXT_PRIMARY))
                                .child(row.text),
                        )
                        .child(
                            div()
                                .text_color(rgb(theme::TEXT_MUTED))
                                .child(row.position_label),
                        ),
                )
            })
    }

    fn render_settings(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let cfg_path_label = self
            .config_path
            .as_ref()
            .map(|p| p.display().to_string())
            .unwrap_or_else(|| "未知路径".into());

        let langs = [
            (Language::Japanese, "ja"),
            (Language::SimplifiedChinese, "zh-CN"),
            (Language::TraditionalChinese, "zh-TW"),
            (Language::English, "en"),
        ];
        let transitions = [
            (TransitionKind::Crossfade, "crossfade"),
            (TransitionKind::Fade, "fade"),
            (TransitionKind::Wipe, "wipe"),
            (TransitionKind::None, "none"),
        ];
        let display_presets = ["default", "fullscreen", "720p", "1080p", "1440p"];

        let setting_row = |label: SharedString, control: AnyElement| -> AnyElement {
            div()
                .w_full()
                .flex()
                .items_center()
                .justify_between()
                .gap_4()
                .py_1()
                .child(
                    div()
                        .w(px(230.))
                        .text_xs()
                        .text_color(rgb(theme::TEXT_SECONDARY))
                        .child(label),
                )
                .child(div().flex_1().child(control))
                .into_any_element()
        };

        let section_box = |title: SharedString, rows: Vec<AnyElement>| -> AnyElement {
            div()
                .w_full()
                .p_3()
                .rounded_lg()
                .bg(rgb(theme::BG_SURFACE_ALT))
                .border_1()
                .border_color(rgb(theme::BORDER_DEFAULT))
                .flex()
                .flex_col()
                .gap_2()
                .child(
                    div()
                        .text_sm()
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(rgb(theme::TEXT_PRIMARY))
                        .child(title),
                )
                .children(rows)
                .into_any_element()
        };

        let ffmpeg_configured = self.settings_inputs.ffmpeg_path.read(cx).value();
        let ffmpeg_resolved = resolve_ffmpeg(&ffmpeg_configured);
        let ready_adapters: Vec<AdapterInfo> = self
            .adapters
            .iter()
            .filter(|a| {
                a.capabilities.status == AdapterStatus::Ready && !a.runtime_options.is_empty()
            })
            .cloned()
            .collect();
        let dynamic_game_sections: Vec<AnyElement> = ready_adapters
            .into_iter()
            .map(|info| {
                let current_vals = self
                    .settings_draft
                    .game_options
                    .get(&info.id)
                    .cloned()
                    .unwrap_or_default();
                let mut rows = Vec::new();
                for spec in info.runtime_options {
                    let adapter_id = info.id.clone();
                    let opt_key = spec.key;
                    let current_val = current_vals
                        .get(opt_key)
                        .cloned()
                        .unwrap_or_else(|| spec.default_value());
                    let control: AnyElement = match spec.kind {
                        GameOptionKind::Bool { .. } => {
                            let is_on = current_val == "true";
                            let next_val = if is_on { "false" } else { "true" };
                            theme::pill_button(
                                SharedString::from(format!("cfg-gopt-{}-{opt_key}", adapter_id)),
                                if is_on { "开启" } else { "关闭" },
                                is_on,
                               false,
                            )
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.settings_draft
                                    .game_options
                                    .entry(adapter_id.clone())
                                    .or_default()
                                    .insert(opt_key.to_owned(), next_val.to_owned());
                                cx.notify();
                            }))
                            .into_any_element()
                        }
                        GameOptionKind::Choice { choices, .. } => div()
                            .flex()
                            .flex_wrap()
                            .gap_1p5()
                            .children(choices.iter().map(|choice| {
                                let adapter_id = adapter_id.clone();
                                let choice_val = choice.value;
                                theme::pill_button(
                                    SharedString::from(format!(
                                        "cfg-gopt-{}-{opt_key}-{choice_val}",
                                        adapter_id
                                    )),
                                    choice.label,
                                    current_val == choice_val,
                                    false,
                                )
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.settings_draft
                                        .game_options
                                        .entry(adapter_id.clone())
                                        .or_default()
                                        .insert(opt_key.to_owned(), choice_val.to_owned());
                                    cx.notify();
                                }))
                            }))
                            .into_any_element(),
                    };
                    rows.push(setting_row(
                        SharedString::from(format!("{} ({opt_key})", spec.label)),
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(control)
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(rgb(theme::TEXT_MUTED))
                                    .child(spec.description),
                            )
                            .into_any_element(),
                    ));
                }
                section_box(
                    SharedString::from(format!("{} 专属选项 [games.{}]", info.display_name, info.id)),
                    rows,
                )
            })
            .collect();

        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .child(
                div()
                    .w_full()
                    .px_4()
                    .py_3()
                    .bg(rgb(theme::BG_SURFACE_ALT))
                    .border_b_1()
                    .border_color(rgb(theme::BORDER_DEFAULT))
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_0p5()
                            .child(
                                div()
                                    .text_base()
                                    .font_weight(gpui::FontWeight::BOLD)
                                    .text_color(rgb(theme::TEXT_PRIMARY))
                                    .child("参数设置（config.toml）"),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(rgb(theme::TEXT_MUTED))
                                    .child(format!("配置文件：{cfg_path_label}")),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                theme::pill_button("cfg-reset", "恢复默认", false, false)
                                    .on_click(cx.listener(|this, _, _, cx| this.reset_settings(cx))),
                            )
                            .child(
                                theme::pill_button("cfg-reload", "重新加载", false, false)
                                    .on_click(cx.listener(|this, _, _, cx| this.reload_settings(cx))),
                            )
                            .child(
                                theme::action_button(
                                    "cfg-save",
                                    "保存配置",
                                    theme::ACCENT_GREEN,
                                    theme::ACCENT_GREEN,
                                    0xffffff,
                                    false,
                                )
                                .on_click(cx.listener(|this, _, _, cx| this.save_settings(cx))),
                            ),
                    ),
            )
            .child(
                div()
                    .id("settings-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .p_4()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .child(section_box(
                        "常规设置 [general]".into(),
                        vec![
                            setting_row(
                                "默认搜索语言".into(),
                                div()
                                    .flex()
                                    .gap_1p5()
                                    .children(langs.into_iter().map(|(lang, label)| {
                                        theme::pill_button(
                                            SharedString::from(format!("cfg-lang-{label}")),
                                            label,
                                            self.settings_draft.language == lang,
                                            false,
                                        )
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.settings_draft.language = lang;
                                            cx.notify();
                                        }))
                                    }))
                                    .into_any_element(),
                            ),
                            setting_row(
                                "默认启用正则表达式搜索".into(),
                                theme::pill_button(
                                    "cfg-regex",
                                    if self.settings_draft.regex { "开启" } else { "关闭" },
                                    self.settings_draft.regex,
                                    false,
                                )
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.settings_draft.regex = !this.settings_draft.regex;
                                    cx.notify();
                                }))
                                .into_any_element(),
                            ),
                            setting_row(
                                "游戏目录或主程序路径".into(),
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .child(div().flex_1().child(self.settings_inputs.game_path.clone()))
                                    .child(
                                        theme::pill_button("cfg-browse-game", "浏览...", false, false)
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                let target = this.settings_inputs.game_path.clone();
                                                this.prompt_folder_into_input(
                                                    target,
                                                    "选择游戏安装目录",
                                                    cx,
                                                );
                                            })),
                                    )
                                    .into_any_element(),
                            ),
                        ],
                    ))
                    .child(section_box(
                        "普通播放 [playback]".into(),
                        vec![
                            setting_row(
                                "启动即自动连续播放 (auto)".into(),
                                theme::pill_button(
                                    "cfg-pb-auto",
                                    if self.settings_draft.playback_auto { "开启" } else { "关闭" },
                                    self.settings_draft.playback_auto,
                                    false,
                                )
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.settings_draft.playback_auto =
                                        !this.settings_draft.playback_auto;
                                    cx.notify();
                                }))
                                .into_any_element(),
                            ),
                            setting_row(
                                "窗口尺寸预设与自定义".into(),
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap_1p5()
                                    .child(
                                        div().flex().gap_1p5().children(
                                            display_presets.into_iter().map(|preset| {
                                                let target =
                                                    self.settings_inputs.playback_display.clone();
                                                theme::pill_button(
                                                    SharedString::from(format!("cfg-pb-disp-{preset}")),
                                                    preset,
                                                    false,
                                                    false,
                                                )
                                                .on_click(cx.listener(move |_, _, _, cx| {
                                                    target.update(cx, |i, cx| {
                                                        i.set_value(preset, cx);
                                                    });
                                                }))
                                            }),
                                        ),
                                    )
                                    .child(self.settings_inputs.playback_display.clone())
                                    .into_any_element(),
                            ),
                            setting_row(
                                "句间转场效果与耗时 (ms)".into(),
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .children(transitions.into_iter().map(|(kind, label)| {
                                        theme::pill_button(
                                            SharedString::from(format!("cfg-pb-tr-{label}")),
                                            label,
                                            self.settings_draft.playback_transition == kind,
                                            false,
                                        )
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.settings_draft.playback_transition = kind;
                                            cx.notify();
                                        }))
                                    }))
                                    .child(
                                        div()
                                            .w(px(110.))
                                            .child(self.settings_inputs.playback_transition_ms.clone()),
                                    )
                                    .into_any_element(),
                            ),
                        ],
                    ))
                    .child(section_box(
                        "视频录制 [recording]".into(),
                        vec![
                            setting_row(
                                "录制窗口尺寸（1080p 屏下自动无边框全屏）".into(),
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap_1p5()
                                    .child(
                                        div().flex().gap_1p5().children(
                                            display_presets.into_iter().map(|preset| {
                                                let target =
                                                    self.settings_inputs.recording_display.clone();
                                                theme::pill_button(
                                                    SharedString::from(format!("cfg-rec-disp-{preset}")),
                                                    preset,
                                                    false,
                                                    false,
                                                )
                                                .on_click(cx.listener(move |_, _, _, cx| {
                                                    target.update(cx, |i, cx| {
                                                        i.set_value(preset, cx);
                                                    });
                                                }))
                                            }),
                                        ),
                                    )
                                    .child(self.settings_inputs.recording_display.clone())
                                    .into_any_element(),
                            ),
                            setting_row(
                                SharedString::from(format!("帧率 FPS (15-{MAX_FPS}) / 句尾留白 (ms)")),
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .child(div().w(px(120.)).child(self.settings_inputs.recording_fps.clone()))
                                    .child(div().w(px(120.)).child(self.settings_inputs.post_line_wait_ms.clone()))
                                    .into_any_element(),
                            ),
                            setting_row(
                                "录制转场效果与耗时 (ms)".into(),
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .children(transitions.into_iter().map(|(kind, label)| {
                                        theme::pill_button(
                                            SharedString::from(format!("cfg-rec-tr-{label}")),
                                            label,
                                            self.settings_draft.recording_transition == kind,
                                            false,
                                        )
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.settings_draft.recording_transition = kind;
                                            cx.notify();
                                        }))
                                    }))
                                    .child(
                                        div()
                                            .w(px(110.))
                                            .child(self.settings_inputs.recording_transition_ms.clone()),
                                    )
                                    .into_any_element(),
                            ),
                            setting_row(
                                "采集鼠标指针 / ffmpeg 路径".into(),
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap_1()
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap_2()
                                            .child(
                                                theme::pill_button(
                                                    "cfg-rec-cursor",
                                                    if self.settings_draft.capture_cursor {
                                                        "录制鼠标"
                                                    } else {
                                                        "隐藏鼠标"
                                                    },
                                                    self.settings_draft.capture_cursor,
                                                    false,
                                                )
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.settings_draft.capture_cursor =
                                                        !this.settings_draft.capture_cursor;
                                                    cx.notify();
                                                })),
                                            )
                                            .child(div().flex_1().child(self.settings_inputs.ffmpeg_path.clone())),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(rgb(theme::TEXT_MUTED))
                                            .child(format!(
                                                "实际使用：{}（{}）",
                                                ffmpeg_resolved.path.display(),
                                                ffmpeg_resolved.source.label()
                                            )),
                                    )
                                    .into_any_element(),
                            ),
                        ],
                    ))
                    .child(section_box(
                        "编码参数 [encoding]".into(),
                        vec![
                            setting_row(
                                "采集阶段 (preset / crf / gop)".into(),
                                div()
                                    .flex()
                                    .gap_2()
                                    .child(div().w(px(140.)).child(self.settings_inputs.capture_preset.clone()))
                                    .child(div().w(px(90.)).child(self.settings_inputs.capture_crf.clone()))
                                    .child(div().w(px(90.)).child(self.settings_inputs.capture_gop.clone()))
                                    .into_any_element(),
                            ),
                            setting_row(
                                "导出阶段 (preset / crf / 音频 kbps)".into(),
                                div()
                                    .flex()
                                    .gap_2()
                                    .child(div().w(px(140.)).child(self.settings_inputs.export_preset.clone()))
                                    .child(div().w(px(90.)).child(self.settings_inputs.export_crf.clone()))
                                    .child(div().w(px(90.)).child(self.settings_inputs.audio_bitrate_kbps.clone()))
                                    .into_any_element(),
                            ),
                        ],
                    ))
                    .child(section_box(
                        "运行时与超时 [runtime]".into(),
                        vec![
                            setting_row(
                                "启动 / 窗口探测 / 首帧超时 (秒)".into(),
                                div()
                                    .flex()
                                    .gap_2()
                                    .child(div().w(px(100.)).child(self.settings_inputs.startup_timeout_secs.clone()))
                                    .child(div().w(px(100.)).child(self.settings_inputs.window_find_timeout_secs.clone()))
                                    .child(div().w(px(100.)).child(self.settings_inputs.first_frame_timeout_secs.clone()))
                                    .into_any_element(),
                            ),
                            setting_row(
                                "握手超时 / 切窗等待 / 心跳 / stats周期 (ms)".into(),
                                div()
                                    .flex()
                                    .gap_2()
                                    .child(div().w(px(100.)).child(self.settings_inputs.recorder_ready_timeout_ms.clone()))
                                    .child(div().w(px(90.)).child(self.settings_inputs.window_settle_ms.clone()))
                                    .child(div().w(px(90.)).child(self.settings_inputs.heartbeat_interval_ms.clone()))
                                    .child(div().w(px(90.)).child(self.settings_inputs.ffmpeg_stats_period_ms.clone()))
                                    .into_any_element(),
                            ),
                        ],
                    ))
                    .children(dynamic_game_sections),
            )
    }

    fn render_modal(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let modal = self.modal.clone()?;
        let body: AnyElement = match modal {
            ModalKind::PickFavorite {
                entries,
                checked_folder_ids,
                is_single_edit,
                error,
            } => {
                let folders = self.favorites.folders.clone();
                let single_entry = is_single_edit.then(|| entries[0].clone());
                let currently_starred = single_entry.as_ref().is_some_and(|e| {
                    !self
                        .favorites
                        .folders_containing(&e.adapter_id, &e.position, e.language)
                        .is_empty()
                });
                let count = entries.len();
                let checked_count = checked_folder_ids.len();
                let modal_title = if is_single_edit {
                    if currently_starred {
                        "管理该台词的收藏夹归属（可多选或取消）".to_owned()
                    } else {
                        "收藏台词到收藏夹（可勾选多个）".to_owned()
                    }
                } else {
                    format!("批量收藏 {count} 条台词到收藏夹（可勾选多个）")
                };
                let confirm_label = if is_single_edit {
                    if checked_count == 0 && currently_starred {
                        "确认取消收藏".to_owned()
                    } else {
                        format!("保存收藏 ({checked_count})")
                    }
                } else {
                    format!("确认收藏到 {checked_count} 个收藏夹")
                };
                let entries_for_clear = entries.clone();

                div()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .child(
                        div()
                            .text_base()
                            .font_weight(gpui::FontWeight::BOLD)
                            .text_color(rgb(theme::TEXT_PRIMARY))
                            .child(modal_title),
                    )
                    .child(
                        div()
                            .id("modal-folder-list")
                            .max_h(px(220.))
                            .overflow_y_scroll()
                            .flex()
                            .flex_col()
                            .gap_1p5()
                            .when(folders.is_empty(), |this| {
                                this.child(
                                    div()
                                        .text_xs()
                                        .text_color(rgb(theme::TEXT_MUTED))
                                        .child("当前没有收藏夹，请在下方创建一个"),
                                )
                            })
                            .children(folders.into_iter().map(|folder| {
                                let fid = folder.id.clone();
                                let checked = checked_folder_ids.contains(&fid);
                                let already_has = single_entry.as_ref().is_some_and(|e| {
                                    folder
                                        .items
                                        .iter()
                                        .any(|ex| ex.matches_key(&e.adapter_id, &e.position, e.language))
                                });
                                let entries_copy = entries.clone();
                                let mut toggled_ids = checked_folder_ids.clone();
                                if checked {
                                    toggled_ids.remove(&fid);
                                } else {
                                    toggled_ids.insert(fid.clone());
                                }
                                div()
                                    .id(SharedString::from(format!("pick-folder-{fid}")))
                                    .w_full()
                                    .px_3()
                                    .py_2()
                                    .rounded_md()
                                    .border_1()
                                    .cursor_pointer()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap_2()
                                    .text_xs()
                                    .when(checked, |d| {
                                        d.bg(rgb(theme::BG_ROW_SELECTED))
                                            .border_color(rgb(theme::ACCENT_BLUE))
                                            .text_color(rgb(0xffffff))
                                    })
                                    .when(!checked, |d| {
                                        d.bg(rgb(theme::BG_SURFACE))
                                            .border_color(rgb(theme::BORDER_DEFAULT))
                                            .text_color(rgb(theme::TEXT_PRIMARY))
                                            .hover(|s| s.bg(rgb(theme::BG_ROW_HOVER)))
                                    })
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.modal = Some(ModalKind::PickFavorite {
                                            entries: entries_copy.clone(),
                                            checked_folder_ids: toggled_ids.clone(),
                                            is_single_edit,
                                            error: None,
                                        });
                                        cx.notify();
                                    }))
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap_2()
                                            .child(theme::checkbox_box(checked))
                                            .child(folder.name),
                                    )
                                    .child(
                                        div()
                                            .text_color(rgb(theme::TEXT_SECONDARY))
                                            .child(if already_has {
                                                format!("{} 条 · 已在此夹", folder.items.len())
                                            } else {
                                                format!("{} 条", folder.items.len())
                                            }),
                                    )
                            })),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(div().flex_1().child(self.modal_input.clone()))
                            .child(
                                theme::pill_button(
                                    "modal-create-and-select",
                                    "新建并勾选",
                                    false,
                                    false,
                                )
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.create_folder_inside_picker(cx);
                                })),
                            ),
                    )
                    .when_some(error, |this, err| {
                        this.child(div().text_xs().text_color(rgb(theme::ACCENT_RED)).child(err))
                    })
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .child(
                                div().when(is_single_edit && currently_starred, |d| {
                                    d.child(
                                        theme::action_button(
                                            "modal-clear-all-favs",
                                            "取消全部收藏",
                                            theme::BG_SURFACE,
                                            theme::ACCENT_RED,
                                            theme::ACCENT_RED,
                                            false,
                                        )
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.sync_single_entry_folders_from_modal(
                                                entries_for_clear.clone(),
                                                BTreeSet::new(),
                                                cx,
                                            );
                                        })),
                                    )
                                }),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .child(
                                        theme::pill_button("modal-cancel", "取消", false, false)
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.modal = None;
                                                cx.notify();
                                            })),
                                    )
                                    .child(
                                        theme::action_button(
                                            "modal-confirm",
                                            confirm_label,
                                            if is_single_edit
                                                && currently_starred
                                                && checked_count == 0
                                            {
                                                theme::ACCENT_RED
                                            } else {
                                                theme::ACCENT_BLUE
                                            },
                                            if is_single_edit
                                                && currently_starred
                                                && checked_count == 0
                                            {
                                                theme::ACCENT_RED
                                            } else {
                                                theme::ACCENT_BLUE
                                            },
                                            0xffffff,
                                            false,
                                        )
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.confirm_pick_favorite(cx);
                                        })),
                                    ),
                            ),
                    )
                    .into_any_element()
            }
            ModalKind::CreateFolder { error, .. } => div()
                .flex()
                .flex_col()
                .gap_3()
                .child(
                    div()
                        .text_base()
                        .font_weight(gpui::FontWeight::BOLD)
                        .text_color(rgb(theme::TEXT_PRIMARY))
                        .child("新建收藏夹"),
                )
                .child(self.modal_input.clone())
                .when_some(error, |this, err| {
                    this.child(div().text_xs().text_color(rgb(theme::ACCENT_RED)).child(err))
                })
                .child(
                    div()
                        .flex()
                        .justify_end()
                        .gap_2()
                        .child(
                            theme::pill_button("modal-cancel", "取消", false, false).on_click(
                                cx.listener(|this, _, _, cx| {
                                    this.modal = None;
                                    cx.notify();
                                }),
                            ),
                        )
                        .child(
                            theme::action_button(
                                "modal-confirm",
                                "创建",
                                theme::ACCENT_BLUE,
                                theme::ACCENT_BLUE,
                                0xffffff,
                                false,
                            )
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.confirm_create_folder(cx);
                            })),
                        ),
                )
                .into_any_element(),
            ModalKind::RenameFolder { error, .. } => div()
                .flex()
                .flex_col()
                .gap_3()
                .child(
                    div()
                        .text_base()
                        .font_weight(gpui::FontWeight::BOLD)
                        .text_color(rgb(theme::TEXT_PRIMARY))
                        .child("重命名收藏夹"),
                )
                .child(self.modal_input.clone())
                .when_some(error, |this, err| {
                    this.child(div().text_xs().text_color(rgb(theme::ACCENT_RED)).child(err))
                })
                .child(
                    div()
                        .flex()
                        .justify_end()
                        .gap_2()
                        .child(
                            theme::pill_button("modal-cancel", "取消", false, false).on_click(
                                cx.listener(|this, _, _, cx| {
                                    this.modal = None;
                                    cx.notify();
                                }),
                            ),
                        )
                        .child(
                            theme::action_button(
                                "modal-confirm",
                                "保存",
                                theme::ACCENT_BLUE,
                                theme::ACCENT_BLUE,
                                0xffffff,
                                false,
                            )
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.confirm_rename_folder(cx);
                            })),
                        ),
                )
                .into_any_element(),
            ModalKind::DeleteFolder { folder_name, .. } => div()
                .flex()
                .flex_col()
                .gap_3()
                .child(
                    div()
                        .text_base()
                        .font_weight(gpui::FontWeight::BOLD)
                        .text_color(rgb(theme::TEXT_PRIMARY))
                        .child("确认删除收藏夹"),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(rgb(theme::TEXT_SECONDARY))
                        .child(format!("确定要删除收藏夹“{folder_name}”及其中的收藏条目吗？")),
                )
                .child(
                    div()
                        .flex()
                        .justify_end()
                        .gap_2()
                        .child(
                            theme::pill_button("modal-cancel", "取消", false, false).on_click(
                                cx.listener(|this, _, _, cx| {
                                    this.modal = None;
                                    cx.notify();
                                }),
                            ),
                        )
                        .child(
                            theme::action_button(
                                "modal-confirm",
                                "确认删除",
                                theme::ACCENT_RED,
                                theme::ACCENT_RED,
                                0xffffff,
                                false,
                            )
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.confirm_delete_folder(cx);
                            })),
                        ),
                )
                .into_any_element(),
        };

        Some(
            div()
                .id("modal-overlay")
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .bg(theme::modal_backdrop())
                .flex()
                .items_center()
                .justify_center()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(
                    div()
                        .w(px(440.))
                        .p_4()
                        .rounded_lg()
                        .bg(rgb(theme::BG_SIDEBAR))
                        .border_1()
                        .border_color(rgb(theme::BORDER_DEFAULT))
                        .shadow_lg()
                        .child(body),
                )
                .into_any_element(),
        )
    }

    fn render_planned_game_view(
        &self,
        note: &'static str,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let info = self.current_adapter();
        let name = info
            .map(|a| a.display_name.clone())
            .unwrap_or_else(|| "其他游戏".into());
        let engine = info.map(|a| a.engine.clone()).unwrap_or_default();
        let first_ready_idx = self
            .adapters
            .iter()
            .position(|a| a.capabilities.status == AdapterStatus::Ready);

        div()
            .flex_1()
            .min_h_0()
            .flex()
            .items_center()
            .justify_center()
            .p_6()
            .child(
                div()
                    .w(px(540.))
                    .p_6()
                    .rounded_lg()
                    .bg(rgb(theme::BG_SURFACE_ALT))
                    .border_1()
                    .border_color(rgb(theme::BORDER_DEFAULT))
                    .flex()
                    .flex_col()
                    .gap_3()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .text_base()
                                    .font_weight(gpui::FontWeight::BOLD)
                                    .text_color(rgb(theme::TEXT_PRIMARY))
                                    .child(format!("{name}（TODO）")),
                            )
                            .child(
                                div()
                                    .px_2()
                                    .py_0p5()
                                    .rounded(px(8.))
                                    .bg(rgb(theme::BG_SURFACE))
                                    .text_xs()
                                    .text_color(rgb(theme::TEXT_SECONDARY))
                                    .child(engine),
                            ),
                    )
                    .child(
                        div()
                            .text_sm()
                            .text_color(rgb(theme::TEXT_SECONDARY))
                            .child(note),
                    )
                    .child(
                        div()
                            .p_3()
                            .rounded_md()
                            .bg(rgb(theme::BG_SURFACE))
                            .border_1()
                            .border_color(rgb(theme::BORDER_DEFAULT))
                            .text_xs()
                            .text_color(rgb(theme::TEXT_MUTED))
                            .child("架构说明：不同游戏在语言种类、双语字幕与引擎启动参数上差异较大。通用框架只负责搜索、收藏、多选编排与独立录屏，具体游戏通过 GameAdapter::capabilities 与 runtime_options 自主声明支持语言与专属运行时选项。"),
                    )
                    .when_some(first_ready_idx, |this, target_idx| {
                        let target_name = self.adapters[target_idx].display_name.clone();
                        this.child(
                            div()
                                .pt_1()
                                .flex()
                                .justify_end()
                                .child(
                                    theme::action_button(
                                        "btn-back-ready-game",
                                        SharedString::from(format!("切换回 {target_name}")),
                                        theme::ACCENT_BLUE,
                                        theme::ACCENT_BLUE,
                                        0xffffff,
                                        false,
                                    )
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.select_adapter(target_idx, cx);
                                    })),
                                ),
                        )
                    }),
            )
    }

    fn render_status_bar(&self) -> impl IntoElement {
        let color = match self.status_tone {
            StatusTone::Info => theme::TEXT_SECONDARY,
            StatusTone::Success => theme::ACCENT_GREEN,
            StatusTone::Error => theme::ACCENT_RED,
        };
        div()
            .w_full()
            .h(px(28.))
            .px_3()
            .bg(rgb(theme::BG_SIDEBAR))
            .border_t_1()
            .border_color(rgb(theme::BORDER_DEFAULT))
            .flex()
            .items_center()
            .justify_between()
            .text_xs()
            .child(div().flex_1().truncate().text_color(rgb(color)).child(self.status_message.clone()))
            .child(
                div()
                    .text_color(rgb(theme::TEXT_MUTED))
                    .child(format!(
                        "{} · {}fps",
                        self.config.recording.display, self.config.recording.fps
                    )),
            )
    }
}

impl Render for GalClipperApp {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !cx.has_active_drag() {
            self.drag_insert_before = None;
        }
        let rows = self.current_rows();
        let rows_len = rows.len();

        let main_content: AnyElement = if matches!(self.active_view, ActiveView::Settings) {
            self.render_settings(cx).into_any_element()
        } else if let AdapterStatus::Planned { note } = self.current_adapter_status() {
            self.render_planned_game_view(note, cx).into_any_element()
        } else {
            match self.active_view.clone() {
                ActiveView::Search => div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .child(self.render_search_header(cx))
                    .child(self.render_action_toolbar(rows_len, cx))
                    .child(self.render_table(rows, cx))
                    .into_any_element(),
                ActiveView::Favorites(folder_id) => div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .child(self.render_favorite_header(&folder_id, cx))
                    .child(self.render_action_toolbar(rows_len, cx))
                    .child(self.render_table(rows, cx))
                    .into_any_element(),
                ActiveView::Settings => self.render_settings(cx).into_any_element(),
            }
        };

        div()
            .relative()
            .size_full()
            .font_family(theme::UI_FONT_FAMILY)
            .bg(rgb(theme::BG_APP))
            .text_color(rgb(theme::TEXT_PRIMARY))
            .track_focus(&self.focus_handle)
            .flex()
            .flex_row()
            .child(self.render_sidebar(cx))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .flex()
                    .flex_col()
                    .child(main_content)
                    .child(self.render_status_bar()),
            )
            .when_some(self.render_modal(cx), |this, modal| this.child(modal))
    }
}

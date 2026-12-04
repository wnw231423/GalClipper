use crate::adapter::{
    DisplayTarget, GameAdapter, GameOptionValues, RecordingHint, RuntimeTuning, TransitionConfig,
    TransitionKind, merge_option_defaults,
};
use crate::catalog::Language;
use crate::games::dracuriot::{
    OPT_BILINGUAL, OPT_PLAY_LANGUAGE, OPT_SUB_LANGUAGE, PlaybackLanguage,
};
use crate::recorder::{DEFAULT_FPS, MAX_FPS, MIN_FPS};
use std::collections::BTreeMap;
use std::env;
use std::error::Error;
use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};

const VALID_X264_PRESETS: &[&str] = &[
    "ultrafast",
    "superfast",
    "veryfast",
    "faster",
    "fast",
    "medium",
    "slow",
    "slower",
    "veryslow",
];

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct GeneralConfig {
    pub language: Language,
    pub regex: bool,
    pub adapter: String,
    pub game_path: String,
}

impl Default for GeneralConfig {
    fn default() -> Self {
        Self {
            language: Language::Japanese,
            regex: false,
            adapter: String::new(),
            game_path: String::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct PlaybackConfig {
    pub auto: bool,
    pub transition: TransitionKind,
    pub transition_ms: u32,
    pub display: DisplayTarget,
}

impl Default for PlaybackConfig {
    fn default() -> Self {
        Self {
            auto: false,
            transition: TransitionKind::Crossfade,
            transition_ms: TransitionConfig::DEFAULT_DURATION_MS,
            display: DisplayTarget::Default,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct RecordingConfig {
    pub display: DisplayTarget,
    pub fps: u32,
    pub post_line_wait_ms: u32,
    pub transition: TransitionKind,
    pub transition_ms: u32,
    pub capture_cursor: bool,
    pub ffmpeg_path: String,
}

impl Default for RecordingConfig {
    fn default() -> Self {
        Self {
            display: DisplayTarget::Default,
            fps: DEFAULT_FPS,
            post_line_wait_ms: RecordingHint::DEFAULT_POST_LINE_WAIT_MS,
            transition: TransitionKind::None,
            transition_ms: 0,
            capture_cursor: false,
            ffmpeg_path: "auto".to_owned(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct EncodingConfig {
    pub capture_preset: String,
    pub capture_crf: u32,
    pub capture_gop: u32,
    pub export_preset: String,
    pub export_crf: u32,
    pub audio_bitrate_kbps: u32,
}

impl Default for EncodingConfig {
    fn default() -> Self {
        Self {
            capture_preset: "ultrafast".to_owned(),
            capture_crf: 16,
            capture_gop: 15,
            export_preset: "medium".to_owned(),
            export_crf: 18,
            audio_bitrate_kbps: 192,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct RuntimeConfig {
    pub startup_timeout_secs: u64,
    pub window_find_timeout_secs: u64,
    pub first_frame_timeout_secs: u64,
    pub recorder_ready_timeout_ms: u32,
    pub window_settle_ms: u32,
    pub heartbeat_interval_ms: u32,
    pub ffmpeg_stats_period_ms: u32,
}

impl Default for RuntimeConfig {
    fn default() -> Self {
        let base = RuntimeTuning::default();
        Self {
            startup_timeout_secs: base.startup_timeout_secs,
            window_find_timeout_secs: 15,
            first_frame_timeout_secs: 15,
            recorder_ready_timeout_ms: base.recorder_ready_timeout_ms,
            window_settle_ms: base.window_settle_ms,
            heartbeat_interval_ms: base.heartbeat_interval_ms,
            ffmpeg_stats_period_ms: 100,
        }
    }
}

/// Top-level user configuration persisted as TOML for CLI and GUI settings.
#[derive(Debug, Clone, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub struct AppConfig {
    pub general: GeneralConfig,
    pub playback: PlaybackConfig,
    pub recording: RecordingConfig,
    pub encoding: EncodingConfig,
    pub runtime: RuntimeConfig,
    /// Per-game runtime option values keyed by adapter ID (`[games.<adapter_id>]`).
    #[serde(default)]
    pub game_options: BTreeMap<String, GameOptionValues>,
}

/// Returns the default configuration file path (`GALC_CONFIG` overrides `%LOCALAPPDATA%\GalClipper\config.toml`).
pub fn default_config_path() -> Result<PathBuf, String> {
    if let Some(path) = env::var_os("GALC_CONFIG").filter(|s| !s.is_empty()) {
        return Ok(PathBuf::from(path));
    }
    env::var_os("LOCALAPPDATA")
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .map(|p| p.join("GalClipper").join("config.toml"))
        .ok_or_else(|| "找不到 LOCALAPPDATA，请设置 GALC_CONFIG 指定配置文件路径".into())
}

impl AppConfig {
    pub fn runtime_tuning(&self) -> RuntimeTuning {
        RuntimeTuning {
            startup_timeout_secs: self.runtime.startup_timeout_secs,
            recorder_ready_timeout_ms: self.runtime.recorder_ready_timeout_ms,
            window_settle_ms: self.runtime.window_settle_ms,
            heartbeat_interval_ms: self.runtime.heartbeat_interval_ms,
        }
    }

    pub fn playback_transition(&self) -> TransitionConfig {
        TransitionConfig {
            kind: self.playback.transition,
            duration_ms: self.playback.transition_ms,
        }
    }

    pub fn recording_transition(&self) -> TransitionConfig {
        TransitionConfig {
            kind: self.recording.transition,
            duration_ms: self.recording.transition_ms,
        }
    }

    /// Resolves effective runtime options for `adapter` by merging registered defaults with saved overrides.
    pub fn game_options_for(&self, adapter: &dyn GameAdapter) -> GameOptionValues {
        let id = adapter.descriptor().id;
        match self.game_options.get(id) {
            Some(saved) => merge_option_defaults(adapter.runtime_options(), saved),
            None => adapter.default_runtime_options(),
        }
    }

    /// Saves `values` for `adapter_id` into `self.game_options`.
    pub fn set_game_options(&mut self, adapter_id: &str, values: GameOptionValues) {
        if values.is_empty() {
            self.game_options.remove(adapter_id);
        } else {
            self.game_options.insert(adapter_id.to_owned(), values);
        }
    }

    /// Validates all configurable ranges and enum invariants.
    pub fn validate(&self) -> Result<(), String> {
        self.playback.display.validate()?;
        self.recording.display.validate()?;

        if self.playback.transition_ms > TransitionConfig::MAX_DURATION_MS {
            return Err(format!(
                "playback.transition_ms 不能超过 {} 毫秒",
                TransitionConfig::MAX_DURATION_MS
            ));
        }
        if self.recording.transition_ms > TransitionConfig::MAX_DURATION_MS {
            return Err(format!(
                "recording.transition_ms 不能超过 {} 毫秒",
                TransitionConfig::MAX_DURATION_MS
            ));
        }
        if !(MIN_FPS..=MAX_FPS).contains(&self.recording.fps) {
            return Err(format!(
                "recording.fps 超出范围：{}，允许 {MIN_FPS}-{MAX_FPS}",
                self.recording.fps
            ));
        }
        if self.recording.post_line_wait_ms > RecordingHint::MAX_POST_LINE_WAIT_MS {
            return Err(format!(
                "recording.post_line_wait_ms 不能超过 {} 毫秒",
                RecordingHint::MAX_POST_LINE_WAIT_MS
            ));
        }

        validate_preset("encoding.capture_preset", &self.encoding.capture_preset)?;
        validate_preset("encoding.export_preset", &self.encoding.export_preset)?;
        if self.encoding.capture_crf > 51 {
            return Err("encoding.capture_crf 必须在 0-51 之间".into());
        }
        if self.encoding.export_crf > 51 {
            return Err("encoding.export_crf 必须在 0-51 之间".into());
        }
        if !(1..=600).contains(&self.encoding.capture_gop) {
            return Err("encoding.capture_gop 必须在 1-600 之间".into());
        }
        if !(64..=512).contains(&self.encoding.audio_bitrate_kbps) {
            return Err("encoding.audio_bitrate_kbps 必须在 64-512 之间".into());
        }

        if !(5..=600).contains(&self.runtime.startup_timeout_secs) {
            return Err("runtime.startup_timeout_secs 必须在 5-600 之间".into());
        }
        if !(1..=120).contains(&self.runtime.window_find_timeout_secs) {
            return Err("runtime.window_find_timeout_secs 必须在 1-120 之间".into());
        }
        if !(1..=120).contains(&self.runtime.first_frame_timeout_secs) {
            return Err("runtime.first_frame_timeout_secs 必须在 1-120 之间".into());
        }
        if !(1_000..=120_000).contains(&self.runtime.recorder_ready_timeout_ms) {
            return Err("runtime.recorder_ready_timeout_ms 必须在 1000-120000 之间".into());
        }
        if self.runtime.window_settle_ms > 5_000 {
            return Err("runtime.window_settle_ms 必须在 0-5000 之间".into());
        }
        if !(10..=1_000).contains(&self.runtime.heartbeat_interval_ms) {
            return Err("runtime.heartbeat_interval_ms 必须在 10-1000 之间".into());
        }
        if !(20..=2_000).contains(&self.runtime.ffmpeg_stats_period_ms) {
            return Err("runtime.ffmpeg_stats_period_ms 必须在 20-2000 之间".into());
        }

        Ok(())
    }

    /// Parses a TOML configuration string, filling omitted sections/keys with defaults.
    pub fn parse_toml(content: &str) -> Result<Self, String> {
        let mut cfg = Self::default();
        let mut section: Option<String> = None;
        let mut legacy_dracuriot = GameOptionValues::new();
        let stripped = content.trim_start_matches('\u{feff}');

        for (idx, raw_line) in stripped.lines().enumerate() {
            let line_no = idx + 1;
            let line = strip_toml_comment(raw_line, line_no)?.trim();
            if line.is_empty() {
                continue;
            }

            if line.starts_with('[') {
                if !line.ends_with(']') {
                    return Err(format!("配置第 {line_no} 行语法错误：段头缺少 ]"));
                }
                let name = line[1..line.len() - 1].trim();
                match name {
                    "general" | "playback" | "recording" | "encoding" | "runtime" => {
                        section = Some(name.to_owned());
                    }
                    other if is_valid_game_section(other) => {
                        section = Some(other.to_owned());
                    }
                    other => {
                        return Err(format!("配置第 {line_no} 行存在未知配置段：[{other}]"));
                    }
                }
                continue;
            }

            let Some((raw_key, raw_val)) = line.split_once('=') else {
                return Err(format!("配置第 {line_no} 行语法错误：缺少 '='"));
            };
            let key = raw_key.trim();
            if key.is_empty() {
                return Err(format!("配置第 {line_no} 行语法错误：键名不能为空"));
            }
            let value = parse_toml_value(raw_val, line_no)?;
            let sec = section.as_deref().unwrap_or("");
            cfg.apply_key_value(sec, key, value, line_no, &mut legacy_dracuriot)?;
        }

        if !legacy_dracuriot.is_empty() {
            let entry = cfg.game_options.entry("dracuriot".to_owned()).or_default();
            for (k, v) in legacy_dracuriot {
                entry.entry(k).or_insert(v);
            }
        }

        cfg.validate()?;
        Ok(cfg)
    }

    fn apply_key_value(
        &mut self,
        section: &str,
        key: &str,
        value: TomlValue,
        line_no: usize,
        legacy_dracuriot: &mut GameOptionValues,
    ) -> Result<(), String> {
        if let Some(adapter_id) = section.strip_prefix("games.") {
            self.game_options
                .entry(adapter_id.to_owned())
                .or_default()
                .insert(key.to_owned(), value.into_option_string());
            return Ok(());
        }

        match (section, key) {
            ("general", "language") => {
                self.general.language = value
                    .into_string(key, line_no)?
                    .parse()
                    .map_err(|e| format!("配置第 {line_no} 行：{e}"))?;
            }
            ("general", "regex") => {
                self.general.regex = value.into_bool(key, line_no)?;
            }
            ("general", "adapter") => {
                self.general.adapter = value.into_string(key, line_no)?;
            }
            ("general", "game_path") => {
                self.general.game_path = value.into_string(key, line_no)?;
            }

            ("playback", "auto") => {
                self.playback.auto = value.into_bool(key, line_no)?;
            }
            ("playback", "transition") => {
                self.playback.transition = value
                    .into_string(key, line_no)?
                    .parse()
                    .map_err(|e| format!("配置第 {line_no} 行：{e}"))?;
            }
            ("playback", "transition_ms") => {
                self.playback.transition_ms = value.into_u32(key, line_no)?;
            }
            ("playback", "display") => {
                self.playback.display = value
                    .into_string(key, line_no)?
                    .parse()
                    .map_err(|e| format!("配置第 {line_no} 行：{e}"))?;
            }
            ("playback", "language") => {
                let parsed: PlaybackLanguage = value
                    .into_string(key, line_no)?
                    .parse()
                    .map_err(|e| format!("配置第 {line_no} 行：{e}"))?;
                legacy_dracuriot.insert(OPT_PLAY_LANGUAGE.to_owned(), parsed.as_str().to_owned());
            }
            ("playback", "bilingual") => {
                let b = value.into_bool(key, line_no)?;
                legacy_dracuriot.insert(
                    OPT_BILINGUAL.to_owned(),
                    if b { "true" } else { "false" }.to_owned(),
                );
            }
            ("playback", "sub_language") => {
                let parsed: Language = value
                    .into_string(key, line_no)?
                    .parse()
                    .map_err(|e| format!("配置第 {line_no} 行：{e}"))?;
                legacy_dracuriot.insert(OPT_SUB_LANGUAGE.to_owned(), parsed.as_str().to_owned());
            }

            ("recording", "display") => {
                self.recording.display = value
                    .into_string(key, line_no)?
                    .parse()
                    .map_err(|e| format!("配置第 {line_no} 行：{e}"))?;
            }
            ("recording", "fps") => {
                self.recording.fps = value.into_u32(key, line_no)?;
            }
            ("recording", "post_line_wait_ms") => {
                self.recording.post_line_wait_ms = value.into_u32(key, line_no)?;
            }
            ("recording", "transition") => {
                self.recording.transition = value
                    .into_string(key, line_no)?
                    .parse()
                    .map_err(|e| format!("配置第 {line_no} 行：{e}"))?;
            }
            ("recording", "transition_ms") => {
                self.recording.transition_ms = value.into_u32(key, line_no)?;
            }
            ("recording", "capture_cursor") => {
                self.recording.capture_cursor = value.into_bool(key, line_no)?;
            }
            ("recording", "ffmpeg_path") => {
                self.recording.ffmpeg_path = value.into_string(key, line_no)?;
            }

            ("encoding", "capture_preset") => {
                self.encoding.capture_preset = value.into_string(key, line_no)?;
            }
            ("encoding", "capture_crf") => {
                self.encoding.capture_crf = value.into_u32(key, line_no)?;
            }
            ("encoding", "capture_gop") => {
                self.encoding.capture_gop = value.into_u32(key, line_no)?;
            }
            ("encoding", "export_preset") => {
                self.encoding.export_preset = value.into_string(key, line_no)?;
            }
            ("encoding", "export_crf") => {
                self.encoding.export_crf = value.into_u32(key, line_no)?;
            }
            ("encoding", "audio_bitrate_kbps") => {
                self.encoding.audio_bitrate_kbps = value.into_u32(key, line_no)?;
            }

            ("runtime", "startup_timeout_secs") => {
                self.runtime.startup_timeout_secs = value.into_u64(key, line_no)?;
            }
            ("runtime", "window_find_timeout_secs") => {
                self.runtime.window_find_timeout_secs = value.into_u64(key, line_no)?;
            }
            ("runtime", "first_frame_timeout_secs") => {
                self.runtime.first_frame_timeout_secs = value.into_u64(key, line_no)?;
            }
            ("runtime", "recorder_ready_timeout_ms") => {
                self.runtime.recorder_ready_timeout_ms = value.into_u32(key, line_no)?;
            }
            ("runtime", "window_settle_ms") => {
                self.runtime.window_settle_ms = value.into_u32(key, line_no)?;
            }
            ("runtime", "heartbeat_interval_ms") => {
                self.runtime.heartbeat_interval_ms = value.into_u32(key, line_no)?;
            }
            ("runtime", "ffmpeg_stats_period_ms") => {
                self.runtime.ffmpeg_stats_period_ms = value.into_u32(key, line_no)?;
            }

            ("", other) => {
                return Err(format!("配置第 {line_no} 行：键 {other} 必须位于某个配置段中"));
            }
            (sec, other) => {
                return Err(format!(
                    "配置第 {line_no} 行存在未知配置项：[{sec}].{other}"
                ));
            }
        }
        Ok(())
    }

    /// Formats the configuration as documented TOML suitable for direct user editing and GUI export.
    pub fn to_toml_string(&self) -> String {
        let mut out = String::from("# GalClipper 配置文件（CLI 与后续 GUI 共用）\n\n");

        out.push_str("[general]\n");
        let _ = writeln!(out, "# 默认搜索语言: ja | en | zh-CN | zh-TW");
        let _ = writeln!(out, "language = {}", quote_toml_str(self.general.language.as_str()));
        let _ = writeln!(out, "# 默认是否将搜索关键词按正则表达式解析（不跨语言匹配）");
        let _ = writeln!(out, "regex = {}", self.general.regex);
        let _ = writeln!(out, "# 默认游戏适配器 ID（留空则自动选择或探测）");
        let _ = writeln!(out, "adapter = {}", quote_toml_str(&self.general.adapter));
        let _ = writeln!(out, "# 默认游戏目录或主程序路径（留空则自动探测 Steam 库）");
        let _ = writeln!(out, "game_path = {}", quote_toml_str(&self.general.game_path));

        out.push_str("\n[playback]\n");
        let _ = writeln!(out, "# 普通播放模式是否默认启用自动连续推进");
        let _ = writeln!(out, "auto = {}", self.playback.auto);
        let _ = writeln!(out, "# 切换台词转场: crossfade | fade | wipe | none");
        let _ = writeln!(out, "transition = {}", quote_toml_str(self.playback.transition.as_str()));
        let _ = writeln!(out, "# 转场耗时（毫秒，0-10000）");
        let _ = writeln!(out, "transition_ms = {}", self.playback.transition_ms);
        let _ = writeln!(out, "# 窗口尺寸: default | fullscreen | 720p | 1080p | 1440p | 宽x高");
        let _ = writeln!(out, "display = {}", quote_toml_str(&self.playback.display.to_string()));

        out.push_str("\n[recording]\n");
        let _ = writeln!(out, "# 录制窗口尺寸（1080p 在 1080p 屏幕下会自动使用无边框全屏）");
        let _ = writeln!(out, "display = {}", quote_toml_str(&self.recording.display.to_string()));
        let _ = writeln!(out, "# 录制帧率（15-60）");
        let _ = writeln!(out, "fps = {}", self.recording.fps);
        let _ = writeln!(out, "# 每句结束后的额外留白（毫秒，0-5000）");
        let _ = writeln!(out, "post_line_wait_ms = {}", self.recording.post_line_wait_ms);
        let _ = writeln!(out, "# 录制模式默认句间转场: none | crossfade | fade | wipe");
        let _ = writeln!(out, "transition = {}", quote_toml_str(self.recording.transition.as_str()));
        let _ = writeln!(out, "# 录制模式转场耗时（毫秒，0-10000）");
        let _ = writeln!(out, "transition_ms = {}", self.recording.transition_ms);
        let _ = writeln!(out, "# 是否采集鼠标指针");
        let _ = writeln!(out, "capture_cursor = {}", self.recording.capture_cursor);
        let _ = writeln!(out, "# ffmpeg 可执行文件路径（auto 优先使用软件自带 deps/ffmpeg/ffmpeg.exe，也可填写自定义路径）");
        let _ = writeln!(out, "ffmpeg_path = {}", quote_toml_str(&self.recording.ffmpeg_path));

        out.push_str("\n[encoding]\n");
        let _ = writeln!(out, "# 全程采集阶段编码预设（ultrafast..veryslow）与质量 CRF（0-51）");
        let _ = writeln!(out, "capture_preset = {}", quote_toml_str(&self.encoding.capture_preset));
        let _ = writeln!(out, "capture_crf = {}", self.encoding.capture_crf);
        let _ = writeln!(out, "capture_gop = {}", self.encoding.capture_gop);
        let _ = writeln!(out, "# 分片导出阶段编码预设、CRF 与 AAC 音频码率（kbps）");
        let _ = writeln!(out, "export_preset = {}", quote_toml_str(&self.encoding.export_preset));
        let _ = writeln!(out, "export_crf = {}", self.encoding.export_crf);
        let _ = writeln!(out, "audio_bitrate_kbps = {}", self.encoding.audio_bitrate_kbps);

        out.push_str("\n[runtime]\n");
        let _ = writeln!(out, "# 游戏启动/窗口探测/首帧超时（秒）与录制就绪握手超时（毫秒）");
        let _ = writeln!(out, "startup_timeout_secs = {}", self.runtime.startup_timeout_secs);
        let _ = writeln!(out, "window_find_timeout_secs = {}", self.runtime.window_find_timeout_secs);
        let _ = writeln!(out, "first_frame_timeout_secs = {}", self.runtime.first_frame_timeout_secs);
        let _ = writeln!(out, "recorder_ready_timeout_ms = {}", self.runtime.recorder_ready_timeout_ms);
        let _ = writeln!(out, "# 切窗或调整分辨率后的稳定等待（毫秒，0-5000）");
        let _ = writeln!(out, "window_settle_ms = {}", self.runtime.window_settle_ms);
        let _ = writeln!(out, "# 录制期画面防休眠微刷新间隔（毫秒，10-1000）");
        let _ = writeln!(out, "heartbeat_interval_ms = {}", self.runtime.heartbeat_interval_ms);
        let _ = writeln!(out, "# ffmpeg 进度汇报间隔（毫秒，20-2000，越小首帧检测越快）");
        let _ = writeln!(out, "ffmpeg_stats_period_ms = {}", self.runtime.ffmpeg_stats_period_ms);

        for (adapter_id, opts) in &self.game_options {
            if opts.is_empty() {
                continue;
            }
            let _ = writeln!(out, "\n[games.{adapter_id}]");
            for (k, v) in opts {
                if v == "true" || v == "false" {
                    let _ = writeln!(out, "{k} = {v}");
                } else {
                    let _ = writeln!(out, "{k} = {}", quote_toml_str(v));
                }
            }
        }

        out
    }

    /// Loads configuration from `path`, returning `Self::default()` if the file does not exist yet.
    pub fn load_or_default(path: &Path) -> Result<Self, Box<dyn Error>> {
        if !path.is_file() {
            return Ok(Self::default());
        }
        let content = fs::read_to_string(path)
            .map_err(|e| format!("读取配置文件 {} 失败：{e}", path.display()))?;
        Self::parse_toml(&content)
            .map_err(|e| format!("解析配置文件 {} 失败：{e}", path.display()).into())
    }

    /// Atomically writes configuration to `path`.
    pub fn save(&self, path: &Path) -> Result<(), Box<dyn Error>> {
        self.validate()?;
        if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
            fs::create_dir_all(parent)?;
        }
        let tmp = path.with_extension(format!("toml.{}.tmp", std::process::id()));
        if let Err(err) = fs::write(&tmp, self.to_toml_string()) {
            let _ = fs::remove_file(&tmp);
            return Err(err.into());
        }
        if let Err(err) = fs::rename(&tmp, path) {
            let _ = fs::remove_file(&tmp);
            return Err(err.into());
        }
        Ok(())
    }
}

fn is_valid_game_section(name: &str) -> bool {
    let Some(id) = name.strip_prefix("games.") else {
        return false;
    };
    !id.is_empty()
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

fn validate_preset(field: &str, preset: &str) -> Result<(), String> {
    if VALID_X264_PRESETS.contains(&preset) {
        Ok(())
    } else {
        Err(format!(
            "{field} 无效的预设 {preset}，可选：{}",
            VALID_X264_PRESETS.join(", ")
        ))
    }
}

fn quote_toml_str(value: &str) -> String {
    let mut out = String::with_capacity(value.len() + 2);
    out.push('"');
    for ch in value.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

enum TomlValue {
    String(String),
    Bool(bool),
    Integer(u64),
}

impl TomlValue {
    fn into_option_string(self) -> String {
        match self {
            Self::String(s) => s,
            Self::Bool(b) => if b { "true" } else { "false" }.to_owned(),
            Self::Integer(n) => n.to_string(),
        }
    }

    fn into_string(self, key: &str, line_no: usize) -> Result<String, String> {
        match self {
            Self::String(s) => Ok(s),
            _ => Err(format!("配置第 {line_no} 行：{key} 的值必须是字符串")),
        }
    }

    fn into_bool(self, key: &str, line_no: usize) -> Result<bool, String> {
        match self {
            Self::Bool(b) => Ok(b),
            _ => Err(format!("配置第 {line_no} 行：{key} 的值必须是布尔值 (true/false)")),
        }
    }

    fn into_u64(self, key: &str, line_no: usize) -> Result<u64, String> {
        match self {
            Self::Integer(n) => Ok(n),
            _ => Err(format!("配置第 {line_no} 行：{key} 的值必须是非负整数")),
        }
    }

    fn into_u32(self, key: &str, line_no: usize) -> Result<u32, String> {
        let val = self.into_u64(key, line_no)?;
        u32::try_from(val).map_err(|_| format!("配置第 {line_no} 行：{key} 的整数超出 u32 范围"))
    }
}

fn strip_toml_comment(line: &str, line_no: usize) -> Result<&str, String> {
    let mut in_double = false;
    let mut in_single = false;
    let mut escaped = false;
    for (idx, ch) in line.char_indices() {
        if in_double {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_double = false;
            }
        } else if in_single {
            if ch == '\'' {
                in_single = false;
            }
        } else {
            match ch {
                '"' => in_double = true,
                '\'' => in_single = true,
                '#' => return Ok(&line[..idx]),
                _ => {}
            }
        }
    }
    if in_double || in_single {
        return Err(format!("配置第 {line_no} 行存在未闭合的字符串引号"));
    }
    Ok(line)
}

fn parse_toml_value(raw: &str, line_no: usize) -> Result<TomlValue, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(format!("配置第 {line_no} 行：等号右侧缺少值"));
    }
    if let Some(rest) = trimmed.strip_prefix('"') {
        let mut out = String::new();
        let mut chars = rest.char_indices();
        let mut closed_at = None;
        while let Some((idx, ch)) = chars.next() {
            match ch {
                '"' => {
                    closed_at = Some(idx);
                    break;
                }
                '\\' => match chars.next() {
                    Some((_, '"')) => out.push('"'),
                    Some((_, '\\')) => out.push('\\'),
                    Some((_, 'n')) => out.push('\n'),
                    Some((_, 'r')) => out.push('\r'),
                    Some((_, 't')) => out.push('\t'),
                    Some((_, other)) => {
                        return Err(format!("配置第 {line_no} 行：不支持的转义字符 \\{other}"));
                    }
                    None => {
                        return Err(format!("配置第 {line_no} 行：字符串末尾转义不完整"));
                    }
                },
                other => out.push(other),
            }
        }
        let end = closed_at.ok_or_else(|| format!("配置第 {line_no} 行：双引号字符串未闭合"))?;
        if !rest[end + 1..].trim().is_empty() {
            return Err(format!("配置第 {line_no} 行：字符串后有多余内容"));
        }
        return Ok(TomlValue::String(out));
    }
    if let Some(rest) = trimmed.strip_prefix('\'') {
        let Some((end, _)) = rest.char_indices().find(|&(_, ch)| ch == '\'') else {
            return Err(format!("配置第 {line_no} 行：单引号字符串未闭合"));
        };
        if !rest[end + 1..].trim().is_empty() {
            return Err(format!("配置第 {line_no} 行：字符串后有多余内容"));
        }
        return Ok(TomlValue::String(rest[..end].to_owned()));
    }
    if trimmed == "true" {
        return Ok(TomlValue::Bool(true));
    }
    if trimmed == "false" {
        return Ok(TomlValue::Bool(false));
    }
    let digits = trimmed.replace('_', "");
    if let Ok(n) = digits.parse::<u64>() {
        return Ok(TomlValue::Integer(n));
    }
    Err(format!("配置第 {line_no} 行：无法解析的值 {trimmed}"))
}

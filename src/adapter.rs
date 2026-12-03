use crate::catalog::{CatalogWriter, Language, Position};
use std::error::Error;
use std::fmt;
use std::path::{Path, PathBuf};
use std::str::FromStr;

/// Static metadata describing a supported game/engine adapter.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GameDescriptor {
    pub id: &'static str,
    pub display_name: &'static str,
    pub engine: &'static str,
    pub catalog_namespace: &'static str,
    pub aliases: &'static [&'static str],
}

/// Summary returned after indexing a game's script directory.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IndexSummary {
    pub scripts: usize,
    pub lines: usize,
}

/// Selected primary subtitle language preference during playback and recording.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub enum PlaybackLanguage {
    #[default]
    Auto,
    Fixed(Language),
}

impl PlaybackLanguage {
    /// Returns the canonical CLI / config identifier for this playback language setting.
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Fixed(lang) => lang.as_str(),
        }
    }

    /// Resolves the effective primary language, falling back to `fallback` when set to `Auto`.
    pub fn resolve(self, fallback: Language) -> Language {
        match self {
            Self::Auto => fallback,
            Self::Fixed(lang) => lang,
        }
    }
}

impl fmt::Display for PlaybackLanguage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for PlaybackLanguage {
    type Err = String;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        let normalized = value.trim().to_ascii_lowercase();
        match normalized.as_str() {
            "" | "auto" | "follow" | "default" => Ok(Self::Auto),
            _ => value
                .trim()
                .parse::<Language>()
                .map(Self::Fixed)
                .map_err(|_| {
                    format!("未知播放语言 {value}，可选 auto、ja、en、zh-CN、zh-TW")
                }),
        }
    }
}

/// Resolved primary and optional secondary subtitle languages passed to the game adapter.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub struct SubtitleConfig {
    pub primary: Language,
    pub secondary: Option<Language>,
}

impl SubtitleConfig {
    /// Builds a validated [`SubtitleConfig`], suppressing duplicate secondary languages.
    pub fn new(primary: Language, bilingual: bool, sub_language: Language) -> Self {
        let secondary = if bilingual && sub_language != primary {
            Some(sub_language)
        } else {
            None
        };
        Self { primary, secondary }
    }

    /// Formats a concise display label such as `zh-CN` or `zh-CN + ja`.
    pub fn display_summary(self) -> String {
        match self.secondary {
            Some(sec) => format!("{} + {sec}", self.primary),
            None => self.primary.to_string(),
        }
    }
}

/// One selected dialogue line scheduled for playback (and optional recording).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlaybackItem {
    pub position: Position,
    pub speaker: String,
    pub text: String,
    pub subtitle: Option<SubtitleConfig>,
}

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize,
)]
pub enum PlaybackMode {
    #[default]
    Interactive,
    Automated,
}

/// Visual transition effect applied when switching between non-contiguous dialogue items.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize,
)]
pub enum TransitionKind {
    #[default]
    Crossfade,
    Fade,
    Wipe,
    None,
}

impl TransitionKind {
    /// Returns the canonical CLI / runtime identifier for this transition effect.
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Crossfade => "crossfade",
            Self::Fade => "fade",
            Self::Wipe => "wipe",
            Self::None => "none",
        }
    }
}

impl fmt::Display for TransitionKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for TransitionKind {
    type Err = String;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value.trim().to_ascii_lowercase().as_str() {
            "crossfade" | "xfade" => Ok(Self::Crossfade),
            "fade" | "black" | "fade-black" => Ok(Self::Fade),
            "wipe" => Ok(Self::Wipe),
            "none" | "off" | "cut" => Ok(Self::None),
            _ => Err(format!(
                "未知转场效果 {value}，可选 crossfade、fade、wipe、none"
            )),
        }
    }
}

/// Transition effect and duration configuration for switching between playlist items.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct TransitionConfig {
    pub kind: TransitionKind,
    pub duration_ms: u32,
}

impl TransitionConfig {
    pub const DEFAULT_DURATION_MS: u32 = 400;
    pub const MAX_DURATION_MS: u32 = 10_000;

    /// Builds a validated [`TransitionConfig`], applying the default duration when omitted.
    pub fn new(kind: TransitionKind, duration_ms: Option<u32>) -> Result<Self, String> {
        let ms = match duration_ms {
            Some(ms) => {
                if ms > Self::MAX_DURATION_MS {
                    return Err(format!("转场耗时不能超过 {} 毫秒", Self::MAX_DURATION_MS));
                }
                ms
            }
            None if kind == TransitionKind::None => 0,
            None => Self::DEFAULT_DURATION_MS,
        };
        Ok(Self {
            kind,
            duration_ms: ms,
        })
    }
}

impl Default for TransitionConfig {
    fn default() -> Self {
        Self {
            kind: TransitionKind::Crossfade,
            duration_ms: Self::DEFAULT_DURATION_MS,
        }
    }
}

/// Target window display mode and resolution during playback/recording.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize,
)]
pub enum DisplayTarget {
    #[default]
    Default,
    BorderlessFullscreen,
    Size {
        width: u32,
        height: u32,
    },
}

impl DisplayTarget {
    pub const MIN_WIDTH: u32 = 320;
    pub const MIN_HEIGHT: u32 = 240;
    pub const MAX_WIDTH: u32 = 7680;
    pub const MAX_HEIGHT: u32 = 4320;

    /// Validates and constructs an explicit pixel-size target.
    pub fn size(width: u32, height: u32) -> Result<Self, String> {
        if !(Self::MIN_WIDTH..=Self::MAX_WIDTH).contains(&width)
            || !(Self::MIN_HEIGHT..=Self::MAX_HEIGHT).contains(&height)
        {
            return Err(format!(
                "窗口尺寸 {width}x{height} 超出支持范围（宽度 {}-{}，高度 {}-{}）",
                Self::MIN_WIDTH,
                Self::MAX_WIDTH,
                Self::MIN_HEIGHT,
                Self::MAX_HEIGHT
            ));
        }
        if width % 2 != 0 || height % 2 != 0 {
            return Err(format!(
                "窗口宽高必须为偶数以兼容视频编码：{width}x{height}"
            ));
        }
        Ok(Self::Size { width, height })
    }

    /// Validates this display target (e.g., when deserialized directly).
    pub fn validate(self) -> Result<(), String> {
        if let Self::Size { width, height } = self {
            Self::size(width, height)?;
        }
        Ok(())
    }

    /// Encodes this target as `(mode, width, height)` fields for adapter runtime files.
    pub fn to_tsv_fields(self) -> (&'static str, u32, u32) {
        match self {
            Self::Default => ("default", 0, 0),
            Self::BorderlessFullscreen => ("fullscreen", 0, 0),
            Self::Size { width, height } => ("size", width, height),
        }
    }
}

impl fmt::Display for DisplayTarget {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Default => f.write_str("default"),
            Self::BorderlessFullscreen => f.write_str("fullscreen"),
            Self::Size { width, height } => write!(f, "{width}x{height}"),
        }
    }
}

impl FromStr for DisplayTarget {
    type Err = String;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        let normalized = value.trim().to_ascii_lowercase();
        match normalized.as_str() {
            "default" | "auto" | "window" => Ok(Self::Default),
            "fullscreen" | "borderless" | "full" => Ok(Self::BorderlessFullscreen),
            "720p" => Self::size(1280, 720),
            "900p" => Self::size(1600, 900),
            "1080p" | "fhd" => Self::size(1920, 1080),
            "1440p" | "2k" | "qhd" => Self::size(2560, 1440),
            "2160p" | "4k" | "uhd" => Self::size(3840, 2160),
            _ => {
                let raw = value.trim();
                let sep = ['x', 'X', '×'];
                let parts: Vec<&str> = raw.split(|c| sep.contains(&c)).collect();
                if parts.len() != 2 {
                    return Err(format!(
                        "未知窗口尺寸 {value}，可使用 default、fullscreen、720p/1080p/1440p/2160p 或 宽x高（如 1920x1080）"
                    ));
                }
                let width = parts[0]
                    .trim()
                    .parse::<u32>()
                    .map_err(|_| format!("无效窗口宽度：{value}"))?;
                let height = parts[1]
                    .trim()
                    .parse::<u32>()
                    .map_err(|_| format!("无效窗口高度：{value}"))?;
                Self::size(width, height)
            }
        }
    }
}

/// Recording parameters passed to a [`GameAdapter`] when recording is enabled.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct RecordingHint {
    pub post_line_wait_ms: u32,
}

impl RecordingHint {
    pub const DEFAULT_POST_LINE_WAIT_MS: u32 = 600;
    pub const MAX_POST_LINE_WAIT_MS: u32 = 5_000;
}

impl Default for RecordingHint {
    fn default() -> Self {
        Self {
            post_line_wait_ms: Self::DEFAULT_POST_LINE_WAIT_MS,
        }
    }
}

/// Runtime timing constants passed to an adapter session.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct RuntimeTuning {
    pub startup_timeout_secs: u64,
    pub recorder_ready_timeout_ms: u32,
    pub window_settle_ms: u32,
    pub heartbeat_interval_ms: u32,
}

impl Default for RuntimeTuning {
    fn default() -> Self {
        Self {
            startup_timeout_secs: 60,
            recorder_ready_timeout_ms: 20_000,
            window_settle_ms: 250,
            heartbeat_interval_ms: 40,
        }
    }
}

/// Playback configuration passed to [`crate::workflow::play_items`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct PlaybackOptions {
    pub mode: PlaybackMode,
    pub transition: TransitionConfig,
    pub display: DisplayTarget,
    pub subtitle: SubtitleConfig,
    pub recording: Option<RecordingHint>,
    pub runtime: RuntimeTuning,
}

/// Generic playback plan passed to a [`GameAdapter`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlaybackPlan {
    pub executable: PathBuf,
    pub items: Vec<PlaybackItem>,
    pub mode: PlaybackMode,
    pub transition: TransitionConfig,
    pub display: DisplayTarget,
    pub subtitle: SubtitleConfig,
    pub recording: Option<RecordingHint>,
    pub runtime: RuntimeTuning,
}

/// Lifecycle events emitted by a running [`PlaybackSession`] for observers/recorders.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PlaybackEvent {
    SessionStarted {
        pid: Option<u32>,
    },
    WindowReady {
        pid: Option<u32>,
        game_tick_ms: Option<u64>,
    },
    RecorderSynced {
        game_tick_ms: u64,
    },
    LineStarted {
        index: usize,
        position: Position,
        game_tick_ms: Option<u64>,
    },
    LineReady {
        index: usize,
        game_tick_ms: Option<u64>,
    },
    LineFinished {
        index: usize,
        game_tick_ms: Option<u64>,
    },
    Completed,
    WindowClosed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlaybackOutcome {
    Completed,
    WindowClosed,
}

/// Receives [`PlaybackEvent`] notifications during playback (e.g. for logging or recording).
pub trait PlaybackObserver {
    fn on_event(&mut self, event: &PlaybackEvent) -> Result<(), Box<dyn Error>> {
        let _ = event;
        Ok(())
    }
}

/// Default observer that ignores playback events.
#[derive(Debug, Default, Clone, Copy)]
pub struct NoopObserver;

impl PlaybackObserver for NoopObserver {}

/// Represents a launched game session executing a [`PlaybackPlan`].
pub trait PlaybackSession {
    fn run(
        self: Box<Self>,
        observer: &mut dyn PlaybackObserver,
    ) -> Result<PlaybackOutcome, Box<dyn Error>>;
}

/// Engine- and game-specific extension point. Implement this trait and register
/// it in `src/games/mod.rs` to add support for a new game.
pub trait GameAdapter: Send + Sync {
    fn descriptor(&self) -> GameDescriptor;

    fn matches_game_path(&self, path: &Path) -> bool {
        self.resolve_executable(Some(path)).is_ok()
    }

    fn resolve_executable(&self, explicit: Option<&Path>) -> Result<PathBuf, Box<dyn Error>>;

    fn index_scripts(
        &self,
        source_dir: &Path,
        writer: &mut CatalogWriter,
    ) -> Result<IndexSummary, Box<dyn Error>>;

    fn launch_playback(
        &self,
        plan: &PlaybackPlan,
        run_dir: &Path,
    ) -> Result<Box<dyn PlaybackSession>, Box<dyn Error>>;

    fn format_position(&self, pos: &Position) -> String {
        pos.to_string()
    }
}

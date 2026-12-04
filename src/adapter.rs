use crate::catalog::{CatalogWriter, Language, Position};
use std::collections::BTreeMap;
use std::error::Error;
use std::fmt;
use std::path::{Path, PathBuf};
use std::str::FromStr;

/// Readiness state of a registered [`GameAdapter`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AdapterStatus {
    #[default]
    Ready,
    Planned {
        note: &'static str,
    },
}

/// Capabilities declared by a [`GameAdapter`] (supported dialogue languages and readiness).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GameCapabilities {
    pub supported_languages: &'static [Language],
    pub status: AdapterStatus,
}

impl Default for GameCapabilities {
    fn default() -> Self {
        Self {
            supported_languages: &[Language::Japanese],
            status: AdapterStatus::Ready,
        }
    }
}

/// One selectable value for a [`GameOptionKind::Choice`] option.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OptionChoice {
    pub value: &'static str,
    pub label: &'static str,
}

/// Type and allowed domain of one game-registered runtime option.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GameOptionKind {
    Bool {
        default: bool,
    },
    Choice {
        choices: &'static [OptionChoice],
        default: &'static str,
    },
}

/// Display condition controlling when an option is relevant in UI/CLI forms.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OptionCondition {
    pub key: &'static str,
    pub equals: &'static str,
}

/// Schema entry describing a game-specific runtime configuration option registered by a [`GameAdapter`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GameOptionSpec {
    pub key: &'static str,
    pub label: &'static str,
    pub description: &'static str,
    pub kind: GameOptionKind,
    pub show_in_toolbar: bool,
    pub visible_when: Option<OptionCondition>,
}

impl GameOptionSpec {
    /// Returns the default serialized string representation (`"true"`/`"false"` or choice `value`).
    pub fn default_value(&self) -> String {
        match self.kind {
            GameOptionKind::Bool { default } => {
                if default { "true" } else { "false" }.to_owned()
            }
            GameOptionKind::Choice { default, .. } => default.to_owned(),
        }
    }
}

/// Per-game key-value runtime option map passed to adapters and persisted under `[games.<id>]`.
pub type GameOptionValues = BTreeMap<String, String>;

/// Returns whether `spec` should currently be displayed given `values`.
pub fn option_is_visible(spec: &GameOptionSpec, values: &GameOptionValues) -> bool {
    let Some(cond) = spec.visible_when else {
        return true;
    };
    values
        .get(cond.key)
        .is_some_and(|v| v == cond.equals)
}

/// Fills missing or unrecognized keys from `specs` defaults while preserving known overrides.
pub fn merge_option_defaults(
    specs: &[GameOptionSpec],
    overrides: &GameOptionValues,
) -> GameOptionValues {
    let mut merged = GameOptionValues::new();
    for spec in specs {
        let value = overrides
            .get(spec.key)
            .cloned()
            .unwrap_or_else(|| spec.default_value());
        merged.insert(spec.key.to_owned(), value);
    }
    merged
}

/// Validates a [`GameOptionValues`] map against a slice of [`GameOptionSpec`] definitions.
pub fn validate_option_values(
    specs: &[GameOptionSpec],
    values: &GameOptionValues,
) -> Result<(), String> {
    for (key, raw) in values {
        let Some(spec) = specs.iter().find(|s| s.key == key) else {
            return Err(format!("未知游戏选项：{key}"));
        };
        match spec.kind {
            GameOptionKind::Bool { .. } => {
                if raw != "true" && raw != "false" {
                    return Err(format!(
                        "游戏选项 {}（{key}）的值无效：{raw}，仅支持 true 或 false",
                        spec.label
                    ));
                }
            }
            GameOptionKind::Choice { choices, .. } => {
                if !choices.iter().any(|c| c.value == raw) {
                    let allowed: Vec<_> = choices.iter().map(|c| c.value).collect();
                    return Err(format!(
                        "游戏选项 {}（{key}）的值无效：{raw}，可选：{}",
                        spec.label,
                        allowed.join(", ")
                    ));
                }
            }
        }
    }
    Ok(())
}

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

/// One selected dialogue line scheduled for playback (and optional recording).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlaybackItem {
    pub position: Position,
    pub speaker: String,
    pub text: String,
    pub language: Option<Language>,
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
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PlaybackOptions {
    pub mode: PlaybackMode,
    pub transition: TransitionConfig,
    pub display: DisplayTarget,
    pub fallback_language: Language,
    pub game_options: GameOptionValues,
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
    pub fallback_language: Language,
    pub game_options: GameOptionValues,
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

    fn capabilities(&self) -> GameCapabilities {
        GameCapabilities::default()
    }

    fn runtime_options(&self) -> &'static [GameOptionSpec] {
        &[]
    }

    fn default_runtime_options(&self) -> GameOptionValues {
        merge_option_defaults(self.runtime_options(), &GameOptionValues::new())
    }

    fn validate_runtime_options(&self, values: &GameOptionValues) -> Result<(), String> {
        validate_option_values(self.runtime_options(), values)
    }

    fn format_runtime_summary(
        &self,
        _values: &GameOptionValues,
        _fallback_language: Language,
    ) -> Option<String> {
        None
    }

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

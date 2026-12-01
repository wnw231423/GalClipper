use crate::catalog::{CatalogWriter, Position};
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

/// One selected dialogue line scheduled for playback (and optional recording).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlaybackItem {
    pub position: Position,
    pub speaker: String,
    pub text: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PlaybackMode {
    #[default]
    Interactive,
    Automated,
}

/// Visual transition effect applied when switching between non-contiguous dialogue items.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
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
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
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

/// Generic playback plan passed to a [`GameAdapter`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlaybackPlan {
    pub executable: PathBuf,
    pub items: Vec<PlaybackItem>,
    pub mode: PlaybackMode,
    pub transition: TransitionConfig,
}

/// Lifecycle events emitted by a running [`PlaybackSession`] for observers/recorders.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PlaybackEvent {
    SessionStarted { pid: Option<u32> },
    LineStarted { index: usize, position: Position },
    LineFinished { index: usize },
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

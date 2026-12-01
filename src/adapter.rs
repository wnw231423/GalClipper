use crate::catalog::{CatalogWriter, Position};
use std::error::Error;
use std::path::{Path, PathBuf};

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

/// Generic playback plan passed to a [`GameAdapter`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlaybackPlan {
    pub executable: PathBuf,
    pub items: Vec<PlaybackItem>,
    pub mode: PlaybackMode,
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

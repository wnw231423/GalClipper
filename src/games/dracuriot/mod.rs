pub mod index;
pub mod play;

use crate::adapter::{
    GameAdapter, GameDescriptor, IndexSummary, PlaybackPlan, PlaybackSession,
};
use crate::catalog::CatalogWriter;
use std::error::Error;
use std::path::{Path, PathBuf};

/// Adapter for `DRACU-RIOT!` (Steam Build 22142323, Kirikiri Z).
pub struct DracuRiotAdapter;

impl GameAdapter for DracuRiotAdapter {
    fn descriptor(&self) -> GameDescriptor {
        GameDescriptor {
            id: "dracuriot",
            display_name: "DRACU-RIOT!",
            engine: "Kirikiri Z",
            catalog_namespace: "1340140",
            aliases: &["dracu-riot", "1340140"],
        }
    }

    fn resolve_executable(&self, explicit: Option<&Path>) -> Result<PathBuf, Box<dyn Error>> {
        play::resolve_game_executable(explicit)
    }

    fn index_scripts(
        &self,
        source_dir: &Path,
        writer: &mut CatalogWriter,
    ) -> Result<IndexSummary, Box<dyn Error>> {
        index::index_scn_directory(source_dir, writer)
    }

    fn launch_playback(
        &self,
        plan: &PlaybackPlan,
        run_dir: &Path,
    ) -> Result<Box<dyn PlaybackSession>, Box<dyn Error>> {
        play::KirikiriSession::launch(plan, run_dir)
    }
}

/// Builds the offline catalogue from the effective, installed SCN resources.
pub fn build_index(dir: &Path, output: &Path) -> Result<(usize, usize), Box<dyn Error>> {
    let summary = crate::workflow::index_game(&DracuRiotAdapter, dir, output)?;
    Ok((summary.scripts, summary.lines))
}

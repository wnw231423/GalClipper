use crate::adapter::{
    AdapterStatus, GameAdapter, GameCapabilities, GameDescriptor, GameOptionSpec, IndexSummary,
    PlaybackPlan, PlaybackSession,
};
use crate::catalog::{CatalogWriter, Language};
use std::error::Error;
use std::path::{Path, PathBuf};

const PLANNED_NOTE: &str = "TODO：该游戏适配器尚未接入。后续接入新游戏时，只需在 src/games/<id>/ 实现 GameAdapter 并注册其支持的语言与运行时选项，无需修改通用核心与界面框架。";

static OTHER_LANGUAGES: &[Language] = &[Language::Japanese];

/// Placeholder adapter demonstrating multi-game extension points and GUI game switching.
pub struct OtherGameAdapter;

impl GameAdapter for OtherGameAdapter {
    fn descriptor(&self) -> GameDescriptor {
        GameDescriptor {
            id: "other",
            display_name: "其他游戏",
            engine: "待接入 (TODO)",
            catalog_namespace: "other",
            aliases: &["todo"],
        }
    }

    fn capabilities(&self) -> GameCapabilities {
        GameCapabilities {
            supported_languages: OTHER_LANGUAGES,
            status: AdapterStatus::Planned { note: PLANNED_NOTE },
        }
    }

    fn runtime_options(&self) -> &'static [GameOptionSpec] {
        &[]
    }

    fn resolve_executable(&self, _explicit: Option<&Path>) -> Result<PathBuf, Box<dyn Error>> {
        Err("该游戏适配器尚未接入（TODO）".into())
    }

    fn index_scripts(
        &self,
        _source_dir: &Path,
        _writer: &mut CatalogWriter,
    ) -> Result<IndexSummary, Box<dyn Error>> {
        Err("该游戏适配器尚未接入（TODO）".into())
    }

    fn launch_playback(
        &self,
        _plan: &PlaybackPlan,
        _run_dir: &Path,
    ) -> Result<Box<dyn PlaybackSession>, Box<dyn Error>> {
        Err("该游戏适配器尚未接入（TODO）".into())
    }
}

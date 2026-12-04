use crate::adapter::{
    AdapterStatus, GameAdapter, IndexSummary, PlaybackItem, PlaybackObserver, PlaybackOptions,
    PlaybackOutcome, PlaybackPlan,
};
use crate::catalog::CatalogWriter;
use crate::config;
use std::env;
use std::error::Error;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

static RUN_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Returns the default configuration file path (`GALC_CONFIG` overrides default).
pub fn config_path() -> Result<PathBuf, String> {
    config::default_config_path()
}

/// Returns the catalog file path for the given adapter (`GALC_CATALOG` overrides default).
pub fn catalog_path_for(adapter: &dyn GameAdapter) -> Result<PathBuf, String> {
    if let Some(path) = env::var_os("GALC_CATALOG").filter(|s| !s.is_empty()) {
        return Ok(path.into());
    }
    let ns = adapter.descriptor().catalog_namespace;
    env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .map(|p| p.join("GalClipper").join(ns).join("dialogue.tsv"))
        .ok_or_else(|| "找不到 LOCALAPPDATA，请设置 GALC_CATALOG 指定离线索引路径".into())
}

/// Runs adapter-specific indexing and writes the unified TSV catalog atomically.
pub fn index_game(
    adapter: &dyn GameAdapter,
    source_dir: &Path,
    output: &Path,
) -> Result<IndexSummary, Box<dyn Error>> {
    if let AdapterStatus::Planned { note } = adapter.capabilities().status {
        return Err(format!(
            "[{}] 暂未接入：{note}",
            adapter.descriptor().display_name
        )
        .into());
    }
    let mut writer = CatalogWriter::create(output)?;
    let summary = adapter.index_scripts(source_dir, &mut writer)?;
    if summary.lines == 0 || writer.count() == 0 {
        return Err("场景文件中没有角色台词".into());
    }
    writer.finish()?;
    Ok(summary)
}

/// Reads an offline dialogue catalog file with a helpful missing-index error.
pub fn load_catalog(path: &Path) -> Result<String, Box<dyn Error>> {
    fs::read_to_string(path).map_err(|e| {
        format!(
            "读取 {} 失败：{e}。请先用 galc index <脚本目录> 建立索引。",
            path.display()
        )
        .into()
    })
}

/// Orchestrates an isolated playback session via the adapter and forwards lifecycle events.
pub fn play_items(
    adapter: &dyn GameAdapter,
    explicit_game: Option<&Path>,
    items: Vec<PlaybackItem>,
    options: PlaybackOptions,
    observer: &mut dyn PlaybackObserver,
) -> Result<PlaybackOutcome, Box<dyn Error>> {
    if items.is_empty() {
        return Err("没有需要播出的台词位置".into());
    }
    if let AdapterStatus::Planned { note } = adapter.capabilities().status {
        return Err(format!(
            "[{}] 暂未接入：{note}",
            adapter.descriptor().display_name
        )
        .into());
    }
    adapter.validate_runtime_options(&options.game_options)?;
    let executable = adapter.resolve_executable(explicit_game)?;
    let timestamp = SystemTime::now().duration_since(UNIX_EPOCH)?.as_millis();
    let seq = RUN_COUNTER.fetch_add(1, Ordering::Relaxed);
    let run_dir = env::temp_dir().join("galclipper").join(format!(
        "{}-{timestamp}-{}-{seq}",
        adapter.descriptor().id,
        std::process::id()
    ));
    fs::create_dir_all(&run_dir)?;

    let plan = PlaybackPlan {
        executable,
        items,
        mode: options.mode,
        transition: options.transition,
        display: options.display,
        fallback_language: options.fallback_language,
        game_options: options.game_options,
        recording: options.recording,
        runtime: options.runtime,
    };

    let result = (|| {
        let session = adapter.launch_playback(&plan, &run_dir)?;
        session.run(observer)
    })();

    match result {
        Ok(outcome) => {
            let _ = fs::remove_dir_all(&run_dir);
            Ok(outcome)
        }
        Err(err) => Err(format!("{err}\n日志目录：{}", run_dir.display()).into()),
    }
}

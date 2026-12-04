pub mod adapter;
pub mod catalog;
pub mod config;
pub mod deps;
pub mod favorites;
pub mod games;
pub mod gui_state;
pub mod recorder;
pub mod registry;
pub mod selection;
pub mod workflow;

pub use adapter::{
    AdapterStatus, DisplayTarget, GameAdapter, GameCapabilities, GameDescriptor, GameOptionKind,
    GameOptionSpec, GameOptionValues, IndexSummary, NoopObserver, OptionChoice, OptionCondition,
    PlaybackEvent, PlaybackItem, PlaybackMode, PlaybackObserver, PlaybackOptions, PlaybackOutcome,
    PlaybackPlan, PlaybackSession, RecordingHint, RuntimeTuning, TransitionConfig, TransitionKind,
    merge_option_defaults, option_is_visible, validate_option_values,
};
pub use catalog::{
    CatalogEntry, CatalogWriter, Language, Position, SearchHit, SearchMode, search,
    search_with_mode, speaker_matches,
};
pub use config::{
    AppConfig, EncodingConfig, GeneralConfig, PlaybackConfig, RecordingConfig, RuntimeConfig,
};
pub use deps::{FfmpegSource, ResolvedFfmpeg, resolve_ffmpeg, resolve_ffmpeg_with_roots};
pub use favorites::{FavoriteEntry, FavoriteFolder, FavoritesStore};
pub use games::{default_registry, dracuriot};
pub use gui_state::{DialogueRow, TableSelection};
pub use recorder::{ClipRecord, RecorderOptions, SegmentRecorder};
pub use registry::GameRegistry;
pub use selection::{parse_selection, select_items, select_positions};

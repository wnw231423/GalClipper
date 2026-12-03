pub mod adapter;
pub mod catalog;
pub mod config;
pub mod favorites;
pub mod games;
pub mod gui_state;
pub mod recorder;
pub mod registry;
pub mod selection;
pub mod workflow;

pub use adapter::{
    DisplayTarget, GameAdapter, GameDescriptor, IndexSummary, NoopObserver, PlaybackEvent,
    PlaybackItem, PlaybackLanguage, PlaybackMode, PlaybackObserver, PlaybackOptions,
    PlaybackOutcome, PlaybackPlan, PlaybackSession, RecordingHint, RuntimeTuning, SubtitleConfig,
    TransitionConfig, TransitionKind,
};
pub use catalog::{
    CatalogEntry, CatalogWriter, Language, Position, SearchHit, SearchMode, search,
    search_with_mode, speaker_matches,
};
pub use config::{
    AppConfig, EncodingConfig, GeneralConfig, PlaybackConfig, RecordingConfig, RuntimeConfig,
};
pub use favorites::{FavoriteEntry, FavoriteFolder, FavoritesStore};
pub use games::{default_registry, dracuriot};
pub use gui_state::{DialogueRow, TableSelection};
pub use recorder::{ClipRecord, RecorderOptions, SegmentRecorder};
pub use registry::GameRegistry;
pub use selection::{parse_selection, select_items, select_positions};

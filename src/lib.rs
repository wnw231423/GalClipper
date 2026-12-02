pub mod adapter;
pub mod catalog;
pub mod config;
pub mod games;
pub mod recorder;
pub mod registry;
pub mod selection;
pub mod workflow;

pub use adapter::{
    DisplayTarget, GameAdapter, GameDescriptor, IndexSummary, NoopObserver, PlaybackEvent,
    PlaybackItem, PlaybackMode, PlaybackObserver, PlaybackOptions, PlaybackOutcome, PlaybackPlan,
    PlaybackSession, RecordingHint, RuntimeTuning, TransitionConfig, TransitionKind,
};
pub use catalog::{
    CatalogEntry, CatalogWriter, Language, Position, SearchHit, SearchMode, search,
    search_with_mode,
};
pub use config::{
    AppConfig, EncodingConfig, GeneralConfig, PlaybackConfig, RecordingConfig, RuntimeConfig,
};
pub use games::{default_registry, dracuriot};
pub use recorder::{ClipRecord, RecorderOptions, SegmentRecorder};
pub use registry::GameRegistry;
pub use selection::{parse_selection, select_items, select_positions};

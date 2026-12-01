pub mod adapter;
pub mod catalog;
pub mod games;
pub mod registry;
pub mod selection;
pub mod workflow;

pub use adapter::{
    GameAdapter, GameDescriptor, IndexSummary, NoopObserver, PlaybackEvent, PlaybackItem,
    PlaybackMode, PlaybackObserver, PlaybackOutcome, PlaybackPlan, PlaybackSession,
    TransitionConfig, TransitionKind,
};
pub use catalog::{CatalogEntry, CatalogWriter, Language, Position, SearchHit, search};
pub use games::{default_registry, dracuriot};
pub use registry::GameRegistry;
pub use selection::{parse_selection, select_items, select_positions};

pub mod dracuriot;
pub mod other;

use crate::registry::GameRegistry;

/// Builds the default registry containing all built-in game adapters.
pub fn default_registry() -> GameRegistry {
    let mut registry = GameRegistry::new();
    registry.register(Box::new(dracuriot::DracuRiotAdapter));
    registry.register(Box::new(other::OtherGameAdapter));
    registry
}

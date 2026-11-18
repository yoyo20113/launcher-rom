//! Socle partagé du Launcher ROM (Rust) : consoles, profils d'émulateurs, comparaison de titres,
//! configuration et types communs. Aucune dépendance vers les autres crates.

pub mod paths;
pub mod profiles;
pub mod store;
pub mod systems;
pub mod titlematch;
pub mod types;

pub use store::Store;
pub use types::{Emulator, Game, OnProgress, Progress};

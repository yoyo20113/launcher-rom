//! Émulateurs du Launcher ROM (Rust) : détection, lancement, registre de la config, installation depuis
//! les sources officielles (avec extraction zip/7z), BIOS/clés/firmware, déchiffreur de ROMs 3DS.
//! Ne dépend que de `lr-base`. Voir API.md pour la correspondance avec les commandes IPC de main.js.

pub mod decrypt3ds;
pub mod emulators;
pub mod extras;
pub mod installer;
pub mod registry;

pub use emulators::{build_command, detect_emulators, launch, new_id, tokenize};
pub use installer::extract;
pub use registry::Registry;

#[cfg(test)]
mod tests {
    /// L'app partage ces structs entre threads via `Arc`.
    #[test]
    fn send_sync() {
        fn ok<T: Send + Sync>() {}
        ok::<crate::Registry>();
        ok::<crate::installer::Catalog>();
    }
}

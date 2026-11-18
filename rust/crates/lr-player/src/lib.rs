//! Tout ce qui touche à un jeu une fois trouvé : personnalisation (nom, image, favoris, statut, collections),
//! sauvegardes (dossier, export / import en zip, import depuis un autre émulateur), liste de jeux et fenêtres
//! de l'émulateur, compte RetroAchievements des émulateurs, codes de triche et mods (patchs, dossiers).
//! Voir rust/AGENTS.md et API.md (commande IPC JS -> fonction Rust).

mod util;

pub mod cheatinstall;
pub mod gamelists;
pub mod gamemeta;
pub mod modfolders;
pub mod mods;
pub mod raconnect;
pub mod savefolder;
pub mod saves;
pub mod userdata;

pub use gamemeta::GameMeta;
pub use mods::Mods;
pub use raconnect::{DpapiProtect, Protect, RaConnect};

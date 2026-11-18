//! Les ROMs du Launcher ROM : lecture du contenu des ROMs, identification, scan de la bibliothèque,
//! jaquettes, listes officielles, contenu par jeu (triches, manuels), RetroAchievements, Shop.
//! Ne dépend que de `lr-base`. Voir API.md pour la correspondance avec les commandes IPC de main.js.

pub mod coverbuild;
pub mod coverdb;
pub mod gamecontent;
pub mod gamedb;
pub mod http;
pub mod identify;
pub mod library;
pub mod retroachievements;
pub mod romid;
pub mod romshop;
pub mod scanner;
pub mod util;

#[cfg(test)]
mod tests;

pub use coverdb::CoverDb;
pub use gamecontent::GameContent;
pub use gamedb::GameDb;
pub use http::{default_http, Http, HttpResponse, SharedHttp};
pub use identify::{By, Identifier, Identity};
pub use library::{game_info, GameInfo, Library};
pub use retroachievements::RetroAchievements;
pub use romid::{read_rom_info, sniff_system, RomInfo};
pub use scanner::{clean_name, scan_library, system_from_path, RomFolder, ScanOptions, ScanResult};

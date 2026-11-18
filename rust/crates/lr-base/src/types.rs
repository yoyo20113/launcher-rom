//! Types partagés entre les crates (ce que la config et l'interface s'échangent).
//! Les champs inconnus sont gardés (`extra`) pour ne rien perdre du config.json écrit par la version JS.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

/// Entrée `config.emulators[]`.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Emulator {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub exe: String,
    #[serde(default)]
    pub args: String,
    #[serde(default)]
    pub systems: Vec<String>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

/// Un jeu trouvé par le scanner (forme envoyée à l'interface en JS).
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Game {
    /// Chemin complet du fichier (identifiant du jeu partout dans la config).
    pub path: String,
    /// Nom affiché.
    pub name: String,
    /// Id de console (voir systems.rs).
    pub system: String,
    /// Nom du fichier avec extension.
    #[serde(default)]
    pub file: String,
    /// Nom du fichier sans extension.
    #[serde(default)]
    pub base: String,
    /// Dossier de ROMs (racine du scan) qui contient le jeu.
    #[serde(default)]
    pub root: String,
    /// Dossier du fichier.
    #[serde(default)]
    pub dir: String,
    /// Titre officiel trouvé (identification), s'il y en a un.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lookup: Option<String>,
    /// Le reste (jaquette, favori, notes… ajoutés par main.js avant l'envoi à l'interface).
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

/// Progression d'une tâche longue (téléchargement, scan, déchiffrement…), envoyée à l'interface.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Progress {
    /// Ce qui progresse (id d'émulateur, chemin…).
    #[serde(default)]
    pub id: String,
    /// Étape lisible (« Téléchargement », « Extraction »…).
    #[serde(default)]
    pub stage: String,
    /// 0.0..=1.0, ou None si inconnu.
    #[serde(default)]
    pub ratio: Option<f64>,
    #[serde(default)]
    pub message: String,
}

/// Rappel de progression passé aux fonctions longues.
pub type OnProgress<'a> = &'a (dyn Fn(Progress) + Send + Sync);

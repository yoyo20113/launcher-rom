# Réécriture Rust du Launcher ROM — contrat commun des agents

Le code de référence est la version Electron/JS à la racine du dépôt (`main.js`, `preload.js`, `lib/*.js`,
`renderer/*`, `scripts/fetch-covers.js`, `test/*.js`). **On ne modifie rien hors de `rust/`.**
D'autres sessions travaillent dans le même dossier : ne touche qu'aux fichiers de ta crate, ne fais aucun
commit, aucun `git checkout`/`stash`/`reset`.

## Disposition

| Crate | Propriétaire | Contenu (port de) |
|---|---|---|
| `crates/lr-base` | déjà écrite | `systems`, `profiles`, `titlematch`, `store`, `paths`, `types` (Emulator, Game, Progress) |
| `crates/lr-emus` | agent « emus » | `emulators`, `registry`, `installer` (+ extraction zip/7z en Rust), `extras`, `decrypt3ds` |
| `crates/lr-roms` | agent « roms » | `romid`, `identify`, `scanner`, `coverdb`, `gamedb`, `gamecontent`, `retroachievements`, `romshop`, `scripts/fetch-covers.js` (module `coverbuild`) |
| `crates/lr-player` | agent « player » | `gamemeta`, `userdata`, `saves`, `savefolder`, `gamelists` (+ `uiauto.ps1`), `raconnect`, `cheatinstall`, `modfolders`, `mods` |
| `app` | agent « ui » | interface egui/eframe 100 % Rust (port de `renderer/*`) + `backend.rs` (port de `main.js` : les 69 commandes IPC) |

Les crates `lr-emus`, `lr-roms`, `lr-player` ne dépendent que de `lr-base` (jamais l'une de l'autre).
Si tu as besoin d'une chose d'une autre crate, recopie la petite fonction (ex. `crc32`) plutôt que de créer
une dépendance. `lr-base` est figée : si un vrai manque bloque, ajoute-le dans ta crate.

## Règles

- **Port fidèle** : même comportement, mêmes formats de fichiers, mêmes clés dans `config.json`
  (camelCase, voir `Store`), mêmes messages en français. Le config.json écrit par la version JS doit être lu
  tel quel par la version Rust. Un module JS = un module Rust du même nom (snake_case).
- **Tout en Rust** : pas de Node, pas de 7zip-bin. Extraction : crates `zip` et `sevenz-rust2`. HTTP : `ureq`
  (bloquant ; les tâches longues tournent dans un thread, l'interface les appelle hors du thread UI).
  Les appels à des programmes externes que le JS fait déjà (lancer un émulateur, `explorer`) restent permis.
- API : fonctions et structs publiques simples, `anyhow::Result` pour les erreurs (messages en français),
  types `serde` (Serialize/Deserialize, `rename_all = "camelCase"`) pour ce que l'interface affiche.
  Les « fabriques » JS (`createGameMeta(store, dir)`…) deviennent des structs (`GameMeta::new(store, dir)`)
  qui gardent un `lr_base::Store` (clonable, partagé). Progression : `lr_base::OnProgress`.
- Les états qui étaient en mémoire (caches) : `Mutex`/`OnceLock` dans la struct ; les structs doivent être
  `Send + Sync` (l'app les partage entre threads via `Arc`).
- Documente en tête de chaque module ce qu'il fait, en français, comme le JS.
- **Tests** : porte les tests JS correspondants (`test/*.js`, et la partie de `test/smoke.js` qui te concerne)
  en tests Rust (`#[cfg(test)]` ou `tests/`). Pas de réseau dans les tests (ou `#[ignore]`).
- Dépendances : déclare-les dans `[workspace.dependencies]` de `rust/Cargo.toml` (ajoute seulement des
  lignes, n'en modifie pas) puis `x = { workspace = true }` dans ta crate. Versions récentes et stables.
- **Compilation** : chaque agent a son propre dossier cible pour ne pas se bloquer :
  `cargo test -p <ta-crate> --target-dir <TARGET>` (le dossier est donné dans ta mission), lancé depuis `rust/`.
  Rust est dans `%USERPROFILE%\.cargo\bin` (en bash : `export PATH="$HOME/.cargo/bin:$PATH"`).
  Fini = `cargo test -p <ta-crate>` vert, `cargo clippy -p <ta-crate>` sans erreur, zéro `todo!()`/`unimplemented!()`.
- En fin de mission, écris `rust/crates/<ta-crate>/API.md` : la liste de ce que l'app doit appeler pour
  chaque commande IPC de `main.js` qui te concerne (nom JS -> fonction Rust), pour l'agent « ui ».

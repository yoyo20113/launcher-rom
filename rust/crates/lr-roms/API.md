# lr-roms : ce que l'app appelle (commandes IPC de main.js -> Rust)

Tout est **bloquant** (réseau `ureq`, lecture de fichiers) : à appeler hors du thread de l'interface
(thread ou pool), sauf mention « instantané ». Les structs sont `Send + Sync` : à garder dans un `Arc`.
Les réponses sont des types `serde` en camelCase, de même forme que les objets renvoyés par main.js.

## Création au démarrage (haut de main.js)

```rust
use lr_roms::*;
let http = default_http();                                   // ureq partagé
let cache = lr_base::paths::cache_dir();                     // %APPDATA%\launcher-rom\cache
let covers_dir = lr_base::paths::cover_db_dir();             // COVERS_DIR (version installée : userData\jaquettes)
let lib = Library::new(store.clone(), &cache, &covers_dir, http.clone());   // coverDb + gamedb + identifier
let retro = RetroAchievements::new(store.clone(), &cache, http.clone());
let content = GameContent::new(store.clone(), &cache, http.clone());
```

`lib.cover_db: Arc<CoverDb>`, `lib.gamedb: Arc<GameDb>`, `lib.identifier: Arc<Identifier>`.
Dossiers de ROMs de la config : `lib.rom_folders()` (`Vec<RomFolder>` = `config.romFolders`).

## Bibliothèque

| IPC JS | Rust |
|---|---|
| `library:scan` | `lib.scan(&lib.rom_folders())` -> `ScanResult { games, unknown, missingFolders }` (instantané : n'utilise que les caches). Ajouter `identifying: bool` côté app. Puis, si `lib.identifier.needs_work(&r.games)`, lancer **un seul** thread : `lib.identifier.prepare(&r.games, &|p| send("library:identifyProgress", p))` ; s'il renvoie `true` -> envoyer `library:identified` (l'interface rescanne). À la fin envoyer `library:identifyProgress` = `null`. Si un scan arrive pendant ce temps : refaire un tour après (`identifyAgain` de main.js). |
| `library:identifyProgress` (événement) | `lr_base::Progress { id: "identify", stage: "identification", ratio, message: "fait/total" }` (le JS envoyait `{ done, total }` : `message` contient `done/total`). |
| scan sans jaquettes (`savesCtx` de main.js) | `scan_library(&folders, &ScanOptions::default())` |
| `game:info` | `game_info(&game_path)` -> `GameInfo { exists, size? }` |
| fermeture (`before-quit`) | `lib.identifier.flush()` |

Chaque `Game` (lr_base) a `path, name, system, file, base, root, dir` et dans `extra` :
`cover` (adresse `file:///…` percent-encodée, comme `pathToFileURL` ; `lr_roms::util::file_url_to_path` la
remet en chemin), `ident: { by, title }`, `group`, `groupTitle`, `versionLabel` (versions d'un même jeu).

## Identification (« Ce n'est pas le bon jeu ? »)

| IPC JS | Rust |
|---|---|
| `identity:search { system, query }` | `lib.identifier.search(system, query)` -> `Vec<String>` (titres officiels) |
| `identity:choose { gamePath, title }` | `lib.identifier.choose(game_path, title)` (`None` = automatique, `Some("")` = « aucun ») puis renvoyer la config (`store.snapshot()`) |

## Base de jaquettes

| IPC JS | Rust |
|---|---|
| `covers:info` | `coverbuild::covers_info(&covers_dir, running)` -> `{ dir, built, total, running }` (`running` = l'app sait si un thread tourne) |
| `covers:build` | dans un thread : `coverbuild::build_cover_db(&covers_dir, Some(cancel), &|p| send("covers:progress", p))` -> `CoverBuildResult { ok, built, error }`. Un seul à la fois (renvoyer le même résultat si déjà en cours). `cancel: Arc<AtomicBool>` mis à `true` à la fermeture (reprend au prochain lancement). Ensuite rescanner. |
| `covers:progress` (événement) | `Progress { id: console, stage: "covers", ratio, message: "3/20 consoles · snes : 250/5000" }` (message prêt à afficher, comme le texte du renderer) |
| `--build-covers` (ligne de commande) | `std::process::exit(coverbuild::run_cli(&args))` (options `--out --only --max --width --dry`, journal `[console] message` sur stdout) |

## RetroAchievements

| IPC JS | Rust |
|---|---|
| `ra:status` | `retro.status()` -> `{ user, hasKey }` |
| `ra:save { user, key }` | `retro.save(user, key)` -> `RaTest { ok, user?, points?, error?, cleared? }` (enregistre `config.retroAchievements` si le site accepte) |
| `ra:game` (game) | `retro.for_game(&game)` -> `RaGameResult { status: nocreds/unsupported/nogame/error/ok, by?, error?, …progression à plat (id, title, icon, total, earned, points, earnedPoints, url, achievements) }` |

(`ra:connect*` = connexion des émulateurs : crate lr-player, pas ici.)

## Contenu pour ce jeu

| IPC JS | Rust |
|---|---|
| `content:cheats` (game) | `content.cheats(&game)` -> `CheatsResult { status: ok/none/unsupported/error, name?, count?, groups?, error? }` |
| `content:manual` (game) | `content.manual(&game)` -> `ManualResult { status, source: local/archive, id?, title?, file?, custom?, url?, thumb? (file:///), error? }` |
| `content:openManual { game, id, title }` | `content.manual_file(&game, id)?` -> `ManualFile { file? , url? }` puis l'app ouvre le PDF / l'adresse (lecteur PDF du système ou navigateur ; une seule fenêtre par fichier en JS) -> `{ ok }` / `{ ok: false, error }` |
| `content:pickManual` (gamePath) | dialogue de fichier (app, filtre PDF) puis `content.set_manual(game_path, Some(&fichier))` -> `{ ok }` |
| `content:clearManual` (gamePath) | `content.set_manual(game_path, None)` -> `{ ok: true }` |

## Shop

| IPC JS | Rust |
|---|---|
| `shop:list` (url) | `romshop::list_server(&url, &http)` -> `ShopList { roms, pages, truncated }` ; si Ok : `store.update(json!({ "shopUrl": url.trim() }))` et renvoyer `{ ok: true, roms, pages, truncated }`, sinon `{ ok: false, error: e.to_string() }` |
| `shop:install { rom, system }` | une ROM à la fois (file d'attente / `Mutex`) : envoyer `shop:progress { id, phase: "queued" }`, puis `romshop::destination_for(&folders, system)` ; si `None` : dialogue « Où ranger les jeux téléchargés ? », ajouter `{ path, system: "auto" }` à `romFolders`, recommencer. Ensuite `romshop::download_rom(&rom, &dest, store shopUrl, &|p| send("shop:progress", …), &http)` -> `Downloaded { path, skipped }` ; renvoyer `{ ok: true, path, skipped, config }` ou `{ ok: false, error }` |
| `shop:progress` (événement) | `Progress { id: rom.id, stage: "download", ratio: pct/100 (None si taille inconnue), message: "octets reçus/total" }` -> le renderer attend `{ id, phase: "download", pct }` : `pct = ratio * 100` |

## Modules (port 1:1 des fichiers JS)

- `romid` (lib/romid.js) : `read_rom_info(chemin, console) -> RomInfo`, `sniff_system`, `crc32`, `n64_to_big_endian`,
  `zip_entries` / `seven_zip_entries` (Rust pur : lecture du sommaire, crate `sevenz-rust2`), `switch_title_id`,
  `SectorReader` / `iso_file`, `param_sfo`.
- `identify` (lib/identify.js) : `Identifier`, `Identity { title, by, how? }`, `By`, `SURE`.
- `scanner` (lib/scanner.js) : `scan_library`, `system_from_path`, `clean_name`, `RomFolder`, `ScanOptions`.
- `coverdb` (lib/coverdb.js) : `CoverDb::new(dir)` : `find`, `exact`, `by_id`, `id_titles`, `available`.
- `gamedb` (lib/gamedb.js) : `GameDb` (`get`, `ensure`, `stale`), `Db` (`by_crc`, `by_serial`, `match_name`, `search`…), `parse_dat`, `build_index`, `norm_serial`, `regions_of`.
- `gamecontent` (lib/gamecontent.js), `retroachievements` (lib/retroachievements.js), `romshop` (lib/romshop.js).
- `coverbuild` (scripts/fetch-covers.js) ; `library` (assemblage de main.js) ; `http` (`Http`, faux serveurs de test) ; `util` (chemins façon Node, `encodeURIComponent`, tri « fr »).

Formats sur disque inchangés (lus tels quels depuis la version JS) : `cache/romid.json`, `cache/gamedb/<console>.json`,
`cache/serials|cheats/…`, `cache/manuals.json`, `cache/ra-games-<id>.json`, `jaquettes/<console>/index.json` ;
clés de config : `identity`, `manuals`, `retroAchievements`, `shopUrl`, `romFolders`.

# lr-player — API pour l'app (commande IPC de main.js -> fonction Rust)

Objets à créer une fois au démarrage (tous `Send + Sync`, à partager en `Arc`) :

```rust
let meta   = lr_player::GameMeta::new(store.clone(), lr_base::paths::covers_dir());
let mods   = lr_player::Mods::new(store.clone(), lr_base::paths::mods_dir());
let ra     = lr_player::RaConnect::new(store.clone(), Arc::new(lr_player::DpapiProtect));
```

Pas d'équivalent de `primeToken` : `DpapiProtect` déchiffre à la demande. Au démarrage, comme en JS,
lancer `ra.sync_all(None)` ~2 s après l'ouverture de la fenêtre (dans un thread).
Un jeton écrit par la version Electron (safeStorage) n'est pas lisible : `ra.status().connected == false`,
l'utilisateur se reconnecte.

Les fonctions marquées **(bloquant)** font du réseau, lancent PowerShell ou parcourent des dossiers : à appeler
hors du thread UI.

## Jeu : nom, image, favori, statut, notes, note, version

Après chaque appel, l'interface relit la config (`store.snapshot()`), comme le `return config` du JS.

| IPC | Rust |
|---|---|
| `game:setName {gamePath, name}` | `meta.set_name(path, name)` |
| `game:pickCover gamePath` | dialogue (rfd, filtres png/jpg/jpeg/webp) puis `meta.set_cover(path, file) -> Result<()>` ; annulé : `{ok:false, canceled:true}` |
| `game:clearCover gamePath` | `meta.clear_cover(path)` |
| `game:setFavorite {gamePath, value}` | `meta.toggle_favorite(path, Some(value)) -> bool` |
| `game:setStatus {gamePath, status}` | `meta.set_status(path, status) -> Result<()>` (`""` efface ; `gamemeta::STATUSES`) |
| `game:setNotes {gamePath, text}` | `meta.set_notes(path, text)` |
| `game:setRating {gamePath, rating}` | `meta.set_rating(path, rating as f64) -> Result<()>` (0 efface) |
| `game:setVersionChoice {group, gamePath}` | `meta.set_version_choice(group, path) -> Result<()>` (`""` = redemander) |

`metaCall` du JS (`{ ok, value, error, config }`) : `Ok(v)` -> `ok: true, value: v` ; `Err(e)` -> `ok: false, error: e.to_string()`.

## Collections

| IPC | Rust |
|---|---|
| `collection:create {name, gamePath}` | `let n = meta.create_collection(name)?;` puis si `gamePath` : `meta.set_in_collection(path, &n, true)?` ; valeur = `n` |
| `collection:rename {name, to}` | `meta.rename_collection(name, to) -> Result<String>` |
| `collection:delete {name}` | `meta.delete_collection(name)` |
| `collection:toggle {gamePath, name, value}` | `meta.set_in_collection(path, name, value) -> Result<()>` |

`gamemeta::file_url(path)` donne l'URL `file:///…` d'une image (même forme que `pathToFileURL`).

## Compte RetroAchievements des émulateurs

| IPC | Rust |
|---|---|
| `ra:connectStatus` | `{ ...ra.status(), emulators: ra.sync_all(None) }` — `RaStatus { user, connected }`, `Vec<EmulatorConnect { id, name, status, error? }>` **(bloquant : lit / écrit des fichiers, `tasklist`)** |
| `ra:connect {user, password}` | `ra.login(user, password) -> LoginResult { ok, error?, user?, emulators? }` **(bloquant, réseau)** |
| `ra:disconnect` | `ra.logout()` puis `{ ok: true }` |
| avant `game:launch`, `emulators:open`, `game:openEmulator` | `ra.sync(&emu) -> Option<ConnectResult>` (None : pas de compte / pas compatible) |

`raconnect::supports(&emu)` : l'émulateur sait-il recevoir le compte. `raconnect::Protect` : trait `encrypt / decrypt`
(implémentation Windows : `DpapiProtect`, jeton enregistré « dpapi:<base64> »).

## Codes de triche dans l'émulateur

Le choix de l'émulateur (`cheatEmulator` du JS : `emulatorId`, sinon défaut de la console, sinon le premier qui
`cheatinstall::supports`) reste dans le backend.

| IPC | Rust |
|---|---|
| `cheats:state {game, emulatorId}` | `{ emulator: emu.name, supported: cheatinstall::supports(&emu), active: cheatinstall::active_cheats(&emu, &game.path) }` |
| `cheats:use {game, emulatorId, cheat, on}` | `cheatinstall::use_cheat(&emu, &game.path, &cheat, on) -> Result<UseCheat { active, file, single }>` ; `Cheat { desc, code, extra? }` = même forme que `lr_roms::gamecontent::Cheat` (conversion par serde) |

Pas d'émulateur : `{ ok:false, error:"Aucun émulateur configuré pour cette console." }` (message du backend).

## Mods

`mods.list(path) -> Vec<ModView { id, name, kind, enabled, missing, emulator }>` sert à `modsReply`.
Le choix de l'émulateur (`modEmulator` du JS, avec son message d'erreur) et `setFolderMod` restent dans le backend :

```rust
// setFolderMod(game, m, enabled)
if !enabled { modfolders::uninstall(m.installed.as_ref()); mods.set_installed(path, &m.id, None); }
else if m.installed.is_none() { let i = modfolders::install(&emu, path, &m.name, &m.file)?; mods.set_installed(path, &m.id, Some(i)); }
```

| IPC | Rust |
|---|---|
| `mods:list {gamePath}` | `mods.list(path)` |
| `mods:add {gamePath, system, files, pick}` | dialogue si `files` vide ; pour chaque fichier : dossier ou `.zip/.7z/.rar` -> `mods.add_folder(path, f, &extract) -> Result<"folder"|"patch">` (`extract` = l'extraction de lr-emus, `&dyn Fn(&Path, &Path) -> Result<()>`) puis `setFolderMod(.., true)` si "folder" ; sinon `mods.add(path, f) -> Result<Vec<ModView>>` |
| `mods:toggle {gamePath, system, id, enabled}` | `mods.get(path, id)` ; `kind == "folder"` -> `setFolderMod` ; sinon `mods.set_enabled(path, id, enabled)` |
| `mods:remove {gamePath, id}` | si `m.installed` : `modfolders::uninstall(m.installed.as_ref())` ; puis `mods.remove(path, id)` |
| `game:launch` | `mods.resolve(&game.path) -> Result<String>` : ROM à donner à l'émulateur (copie patchée si besoin) **(bloquant : lit/écrit la ROM)** |

`modfolders::supports(&emu)`, `modfolders::find_root(dir, 4)`, `mods::apply_patch(rom, patch)` sont aussi publics.

## Dossier de sauvegarde, réglages dans l'émulateur

| IPC | Rust |
|---|---|
| `game:openSaveFolder {game, emulatorId}` | (émulateur choisi par le registre) `savefolder::find_save(&emu, &game.path) -> Result<SaveLocation { path, file, exact, reason? }>` ; `file` -> `explorer /select,"path"`, sinon ouvrir le dossier ; réponse `{ ok:true, emulator, ...location }` ou `{ ok:false, error, emulator }` |
| `game:openEmulator {game, emulatorId, graphicPacks}` | `let list = gamelists::add_to_game_list(&emu, &game.path)` (`GameListResult { status, hint?, file?, error? }`) ; `status == "running"` -> message du JS ; `gamelists::is_running(&emu.exe)` sinon `openEmulator` ; `graphicPacks` -> `gamelists::cemu_graphic_packs(&emu)` (`{ dir, installed }`) ; si `added`/`present` et `gamelists::can_open_in_emulator(&emu, Window::GraphicPacks / Window::Settings)` -> `auto = gamelists::open_in_emulator(&emu, &game.path, what, 45)` (`AutoResult { ok, step, error? }`) **(bloquant, jusqu'à ~60 s)** |

`open_in_emulator` lance le script `uiauto.ps1` (embarqué dans la crate, écrit dans `%TEMP%`) avec `powershell.exe`,
exactement comme la version JS.

## Export / import des sauvegardes

`SavesCtx { games: scan de la bibliothèque, emulators: config.emulators, defaults: config.defaults }`.

| IPC | Rust |
|---|---|
| `saves:export` | `let found = saves::collect_saves(&ctx)` (`Collected { items, games, consoles }`) ; vide -> « Aucune sauvegarde trouvée pour les jeux de ta bibliothèque. » ; dialogue d'enregistrement (`Sauvegardes-AAAA-MM-JJ.zip` dans Documents) ; `saves::write_export(&found.items, &dest)?` ; réponse `{ ok, file, files: items.len(), games, consoles }` **(bloquant)** |
| `saves:import` | dialogue (multi-sélection, filtres du JS) ; `saves::import_saves(&files, &ctx) -> Result<ImportReport { placed, replaced, same, skipped: [{name, reason}] }>` **(bloquant)** |

## Import des réglages d'un autre émulateur

| IPC | Rust |
|---|---|
| `userdata:plan {targetId, sourceDir}` | `userdata::plan_import(&emu, source_dir) -> ImportPlan { ok, error?, srcRoot, destRoot, items }` |
| `userdata:apply {targetId, sourceDir, ids, replaceIds}` | `userdata::apply_import(&emu, source_dir, &ids, &replace_ids) -> ImportResult { ok, error?, copied, replaced, skipped, failed }` |
| `userdata:can ids` | `ids -> userdata::can_import(&emu)` |

Émulateur introuvable : `{ ok:false, error:"Émulateur introuvable." }` (backend).

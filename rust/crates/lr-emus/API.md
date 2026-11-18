# lr-emus — API pour l'app (agent « ui »)

Crate : `lr_emus` (dépend seulement de `lr-base`). Modules : `emulators`, `registry`, `installer`, `extras`, `decrypt3ds`.

À créer une fois dans le backend, à côté du `Store` (tous `Send + Sync`, à partager via `Arc`) :

```rust
let registry = lr_emus::Registry::new(store.clone());       // createRegistry(store)
let catalog  = lr_emus::installer::Catalog::new();          // cache des versions + installations en cours
```

Au démarrage (`app.whenReady`) : `lr_emus::installer::clean_downloads(Path::new(&install_root))`
(efface `<installRoot>\_telechargements`).

Les fonctions longues (réseau, extraction, déchiffrement) sont bloquantes : à appeler hors du thread UI.
La progression arrive en `lr_base::Progress { id, stage, ratio, message }` ; `message` contient déjà le libellé
que l'interface JS affichait (`progressLabel` / `Déchiffrement — x / y (n %)`), `ratio` = pct / 100 (`None` =
barre indéterminée).

## Commandes IPC (main.js -> Rust)

| IPC JS | Rust | Réponse JS à reconstruire |
|---|---|---|
| `registry:update (id, patch)` | `registry.update(&id, &EmulatorPatch, true)` (écriture différée) ; si `patch.exe` : `raConnect.sync(emu)` (lr-player) | `config` |
| `registry:importIfInstalled (id)` | `registry.import_if_installed(&id) -> Option<Imported>` (`{ into: {id,name}, fromDir }`) | `{ result, config }` |
| `registry:remove (id)` | `registry.remove(&id)` | `config` |
| `emulators:removeAll ({ids, installedId, deleteFiles})` | `registry.remove_all(&ids, installed_id, delete_files) -> Option<String>` (= `filesError` ; oublie `config.installed[installedId]`, n'efface que sous `installRoot`) | `{ config, filesError }` |
| `registry:setDefault (system, id)` | `registry.set_default(&system, Some(&id))` (`None`/`""` = demander à chaque fois) | `config` |
| `emulators:new` | `registry.add_blank() -> Emulator` | `{ emulator, config }` |
| `emulators:detect (folder)` | `registry.add_detected(emulators::detect_emulators(&folder)) -> Detected { added, merged }` ; puis `raConnect.syncAll(added)` | `{ added, merged, ra, config }` |
| `emulators:open (id)` | `raConnect.sync(emu)` puis `emulators::open_alone(registry.get(&id).as_ref()) -> Result<String>` (nom) | `{ ok: true, emulator }` / `{ ok: false, error }` |
| `catalog:list` | `installer::catalog_for_ui() -> Vec<CatalogItem>` | tel quel |
| `catalog:check (force)` | `catalog.check(&store, force) -> Map<id, { latest, upToDate } \| { error }>` (cache 30 min, 1 min après une erreur) | tel quel |
| `catalog:install (id)` + évènement `install:progress` | `catalog.install(&registry, &id, &on_progress) -> Result<Installation { version, added }>` : installe dans `config.installRoot`, ajoute au registre, écrit `config.installed[id] = { version, build, dir, date }`. Refuse si déjà en cours (« Installation déjà en cours. »). Puis `raConnect.syncAll(added)` | `{ ok: true, version, added, ra, config }` / `{ ok: false, error }` |
| `extras:missing (ids)` | pour chaque id : `extras::missing_dependencies(registry.get(&id).as_ref()) -> Vec<Missing>` | `{ id: [...] }` |
| `extras:scan (folder)` | si le dossier existe : `extras::plan_extras(&folder, &registry.emulators()) -> Vec<PlanItem>` | `{ ok: true, items }` / `{ ok: false, error: "Dossier introuvable." }` |
| `extras:apply (folder)` | `extras::apply_extras(extras::plan_extras(&folder, &registry.emulators())) -> Applied { copied, failed }` (re-planifie : l'UI ne donne jamais de destination) | `{ ok: true, copied, failed }` |
| `decrypt:info` | `decrypt3ds::info(&store)` (= `{ keys, folders }`) ; ou `decrypt3ds::azahar_keys_path(&store)` | tel quel |
| `dialog:keys` | dialogue de fichier (app), puis `store.set("azaharKeys", chemin)` | chemin |
| `decrypt:run ({input, folder})` + évènement `decrypt:progress` | `decrypt3ds::run(&input, &folder, decrypt3ds::azahar_keys_path(&store).as_deref(), &on_progress) -> Result<DecryptRun { output, alreadyClear }>` (un seul à la fois, `.part` renommé à la fin, mêmes messages d'erreur que main.js) | `{ ok: true, output, alreadyClear }` / `{ ok: false, error }` |
| `game:launch ({game, emulatorId, remember})` + évènement `game:exited` | voir ci-dessous | |
| `game:openSaveFolder`, `game:openEmulator` | `registry.resolve_for_launch(&game.system, emulator_id, false)` pour choisir l'émulateur | `{ ok:false, error }` / `{ ok:false, choose, systemName }` |
| `cheats:*`, `mods:*` (choix de l'émulateur) | `registry.get(id)`, `registry.default_for(system)`, `registry.emulators()` | |
| `mods:add` (archives) | `lr_emus::extract(&archive, &dest)` (zip / 7z) à passer à lr-player | |

### game:launch

```rust
if !Path::new(&game.path).exists() { return { ok: false, error: format!("ROM introuvable : {}", game.path) } }
match registry.resolve_for_launch(&game.system, emulator_id.as_deref(), remember) {
    Resolved::Error { error } => { ok: false, error },
    Resolved::Choose { choose, system_name } => { ok: false, choose, systemName },
    Resolved::Emulator { emulator } => {
        raConnect.sync(&emulator);
        let rom = mods.resolve(&game.path)?;            // lr-player (ROM d'origine ou copie moddée)
        let reg = Arc::clone(&registry); let path = game.path.clone();   // registry : Arc<Registry>
        lr_emus::launch(&emulator, &rom, Some(Box::new(move |ms| {
            reg.add_playtime(&path, ms);
            // envoyer « game:exited » { path, stats: reg.stat_value(&path) } à l'interface
        })))?;                                          // Err -> { ok: false, error }
        registry.record_play(&game.path);
        // { ok: true, emulator: emulator.name, config }
    }
}
```

`on_exit` est appelé depuis un thread quand l'émulateur se ferme (durée de la session en ms).

## Autres fonctions utiles

- `emulators::build_command(&emu, rom) -> Command { exe, args, cwd }`, `tokenize`, `new_id`, `find_exes`, `presets()`.
- `installer::{by_id, CATALOG, resolve_downloads, latest_version, latest_version_with, is_up_to_date, install, install_with, download_once, find_file, apply_portable}` — les variantes `_with` prennent une lecture JSON (`GetJson`) pour tester sans réseau.
- `decrypt3ds::{decrypt_rom, parse_keys, load_keys, normal_key, base_iv, iv_at, find_keys_file, free_output_path}`.
- `extras::RULES` (règles BIOS/clés/firmware), `registry.stat(path) -> Option<Stat>`.

## Écarts avec la version JS

- Extraction en Rust (zip : Stored/Deflate/Deflate64 ; 7z : LZMA, LZMA2, BCJ, BCJ2, Delta, Deflate, PPMd).
  **RAR non pris en charge** (7zip-bin le gérait) : message « les archives RAR ne sont pas prises en charge ».
  Les entrées d'archive qui sortiraient du dossier (`..`, chemin absolu) sont ignorées.
- La progression de téléchargement est limitée à ~10 messages/s (le JS en envoyait un par paquet).
- Les messages d'erreur système (copie, ouverture de fichier) sont ceux de Rust, pas ceux de Node.

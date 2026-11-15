// Test rapide sans Electron : faux dossier de ROMs + faux émulateurs.
// Lancer avec : npm test
const fs = require('fs');
const os = require('os');
const path = require('path');
const assert = require('assert');
const { scanLibrary } = require('../lib/scanner');
const { detectEmulators, buildCommand, launch } = require('../lib/emulators');
const extras = require('../lib/extras');
const { spawnSync } = require('child_process');
const { createGameMeta } = require('../lib/gamemeta');
const userdata = require('../lib/userdata');
const installer = require('../lib/installer');
const { PROFILES } = require('../lib/profiles');
const { createStore, memoryAdapter } = require('../lib/store');
const { createRegistry } = require('../lib/registry');
const { createLocations } = require('../lib/locations');
// Dossiers système d'un faux utilisateur (aucun test ne touche au vrai AppData)
const sysDirs = (home) => ({ appdata: path.join(home, 'Roaming'), localappdata: path.join(home, 'Local'), documents: path.join(home, 'Documents') });

const tmp = fs.mkdtempSync(path.join(os.tmpdir(), 'launcher-test-'));
const later = [];
const test = (fn) => later.push(fn().catch((e) => { console.error(e); process.exit(1); }));
const touch = (p) => { fs.mkdirSync(path.dirname(p), { recursive: true }); fs.writeFileSync(p, ''); };

// --- ROMs ---
const roms = path.join(tmp, 'ROMs');
touch(path.join(roms, 'Super Mario World (USA).sfc'));
touch(path.join(roms, 'covers', 'Super Mario World (USA).png'));
touch(path.join(roms, 'GBA', 'Pokemon Emeraude (France).gba'));
touch(path.join(roms, 'PS2', 'Shadow of the Colossus.iso'));      // .iso -> PS2 grâce au dossier
touch(path.join(roms, 'GameCube', 'Zelda Wind Waker.rvz'));
touch(path.join(roms, 'PS1', 'FF7', 'Final Fantasy VII.cue'));    // .cue gardé, .bin ignoré
touch(path.join(roms, 'PS1', 'FF7', 'Final Fantasy VII (Track 1).bin'));
touch(path.join(roms, 'Divers', 'mystere.iso'));                   // ambigu -> non reconnu
touch(path.join(roms, 'Divers', 'readme.txt'));
const forced = path.join(tmp, 'Mes jeux PSP');
touch(path.join(forced, 'Patapon.iso'));                           // forcé en PSP

const { games, unknown } = scanLibrary([
  { path: roms, system: 'auto' },
  { path: forced, system: 'psp' },
  { path: path.join(tmp, 'nexistepas'), system: 'auto' },
]);
const bySys = Object.fromEntries(games.map((g) => [g.name, g.system]));
console.log('Jeux trouvés :', bySys);
assert.equal(bySys['Super Mario World'], 'snes');
assert.equal(bySys['Pokemon Emeraude'], 'gba');
assert.equal(bySys['Shadow of the Colossus'], 'ps2');
assert.equal(bySys['Zelda Wind Waker'], 'gamecube');
assert.equal(bySys['Final Fantasy VII'], 'ps1');
assert.equal(bySys['Patapon'], 'psp');
assert.equal(games.length, 6, 'la piste .bin ne doit pas être comptée');
assert.ok(games.find((g) => g.name === 'Super Mario World').cover?.startsWith('file:'), 'jaquette trouvée');
assert.deepEqual(unknown.map((u) => path.basename(u)), ['mystere.iso']);

// --- Détection d'émulateurs ---
const emus = path.join(tmp, 'Emulateurs');
touch(path.join(emus, 'RetroArch', 'retroarch.exe'));
touch(path.join(emus, 'RetroArch', 'cores', 'snes9x_libretro.dll'));
touch(path.join(emus, 'RetroArch', 'cores', 'genesis_plus_gx_libretro.dll'));
touch(path.join(emus, 'Dolphin-x64', 'Dolphin.exe'));
touch(path.join(emus, 'pcsx2', 'pcsx2-qt.exe'));
touch(path.join(emus, 'ppsspp', 'PPSSPPWindows64.exe'));
touch(path.join(emus, 'ppsspp', 'unins000.exe'));
const found = detectEmulators(emus);
console.log('Émulateurs détectés :', found.map((e) => `${e.name} -> ${e.systems.join(',')}`));
assert.ok(found.some((e) => e.name === 'RetroArch (snes9x)' && e.systems.includes('snes')));
assert.ok(found.some((e) => e.name === 'RetroArch (genesis_plus_gx)' && e.systems.includes('megadrive')));
assert.ok(found.some((e) => e.name === 'Dolphin'));
assert.ok(found.some((e) => e.name === 'PCSX2'));
assert.ok(found.some((e) => e.name === 'PPSSPP'));
assert.equal(found.length, 5);

// --- Construction de la commande ---
const ra = found.find((e) => e.name === 'RetroArch (snes9x)');
const rom = games.find((g) => g.system === 'snes').path;
const cmd = buildCommand(ra, rom);
assert.deepEqual(cmd.args, ['-L', path.join(emus, 'RetroArch') + '\\cores\\snes9x_libretro.dll', '-f', rom]);

// --- Registre d'émulateurs (stockage en mémoire) ---
{
  const adapter = memoryAdapter();
  const store = createStore(adapter, { emulators: [], defaults: {}, stats: {}, romFolders: ['x'] });
  const reg = createRegistry(store);
  assert.equal(reg.addDetected(found).added.length, 5);
  assert.equal(reg.addDetected(found).added.length, 0, 'pas de doublon');
  assert.equal(adapter.saved.emulators.length, 5, 'persisté');
  assert.deepEqual(adapter.saved.romFolders, ['x'], 'les autres clés sont conservées');

  assert.match(reg.resolveForLaunch('n64').error, /Aucun émulateur/);
  assert.equal(reg.resolveForLaunch('ps2').emulator.name, 'PCSX2', 'candidat unique');

  const extra = reg.addBlank();
  reg.update(extra.id, { name: 'PCSX2 bis', systems: ['ps2'] });
  const ask = reg.resolveForLaunch('ps2');
  assert.deepEqual(ask.choose.map((c) => c.name).sort(), ['PCSX2', 'PCSX2 bis'], 'plusieurs candidats : demander');
  assert.equal(reg.resolveForLaunch('ps2', extra.id, true).emulator.id, extra.id);
  assert.equal(reg.resolveForLaunch('ps2').emulator.id, extra.id, 'défaut mémorisé');
  reg.remove(extra.id);
  assert.equal(reg.resolveForLaunch('ps2').emulator.name, 'PCSX2', 'défaut supprimé avec son émulateur');

  reg.recordPlay('a.iso'); reg.recordPlay('a.iso');
  assert.equal(adapter.saved.stats['a.iso'].plays, 2);
  reg.addPlaytime('a.iso', 90000); reg.addPlaytime('a.iso', 30000);
  reg.addPlaytime('jamais-lance.iso', 5000); // pas de stats : ignoré
  reg.recordPlay('a.iso');
  assert.equal(adapter.saved.stats['a.iso'].time, 120000, 'temps de jeu cumulé et gardé au lancement suivant');
  assert.equal(adapter.saved.stats['a.iso'].plays, 3);
  assert.equal(adapter.saved.stats['jamais-lance.iso'], undefined);
}

// --- Profils d'émulateurs : détection et catalogue viennent de la même table ---
for (const c of installer.CATALOG) {
  assert.ok(c.systems.length, `${c.id} : au moins une console`);
  assert.ok(PROFILES.some((p) => p.id === c.id && p.exe), `${c.id} : un profil avec exécutable`);
}
assert.deepEqual(installer.byId.retroarch.systems, ['nes', 'snes', 'n64', 'gb', 'gbc', 'gba', 'megadrive', 'mastersystem', 'gamegear', 'arcade']);

// --- Sources de release (faux getJson : aucun accès réseau) ---
(async () => {
  const fake = async (url) => {
    if (url.includes('PCSX2/pcsx2')) return { tag_name: 'v2.0.1', assets: [{ name: 'pcsx2-v2.0.1-windows-x64-Qt.7z', id: 7, browser_download_url: 'http://x/pcsx2.7z' }] };
    if (url.includes('stenzek/duckstation')) return { tag_name: 'latest', published_at: '2026-01-02T00:00:00Z', assets: [{ name: 'duckstation-windows-x64-release.zip', id: 9, updated_at: '2026-03-04T00:00:00Z', browser_download_url: 'http://x/ds.zip' }] };
    if (url.includes('libretro/RetroArch')) return { tag_name: 'v1.19.0' };
    if (url.includes('dolphin-emu.org')) return { shortrev: '2412', hash: 'abc', artifacts: [{ system: 'Windows x64', url: 'http://x/dolphin-x64.7z' }] };
    throw new Error('url inattendue : ' + url);
  };
  const pcsx2 = await installer.resolveDownloads(installer.byId.pcsx2, fake);
  assert.equal(pcsx2.version, 'v2.0.1');
  assert.equal(pcsx2.files[0].url, 'http://x/pcsx2.7z');
  const ds = await installer.resolveDownloads(installer.byId.duckstation, fake);
  assert.equal(ds.version, '2026-03-04', 'tag « latest » : on affiche la date');
  assert.equal(ds.build, 'latest#9');
  const ra = await installer.resolveDownloads(installer.byId.retroarch, fake);
  assert.equal(ra.files.length, 1 + 7, 'RetroArch + 7 cœurs');
  assert.equal((await installer.latestVersion('dolphin', fake)).version, '2412');
  assert.ok(installer.isUpToDate({ build: 'latest#9' }, ds));
  assert.ok(!installer.isUpToDate({ build: 'latest#8' }, ds));
})().catch((e) => { console.error(e); process.exit(1); });

// --- BIOS & clés : classement et copie vers les bons émulateurs ---
test(async () => {
  const x = path.join(tmp, 'extras');
  const put = (rel, size) => { const p = path.join(x, rel); fs.mkdirSync(path.dirname(p), { recursive: true }); fs.writeFileSync(p, Buffer.alloc(size, 1)); };
  put('scph5501.bin', 512 * 1024);               // BIOS PS1
  put('Sony/scph70012.bin', 4 * 1024 * 1024);    // BIOS PS2 (sous-dossier)
  put('keys.txt', 10);                           // Wii U
  put('aes_keys.txt', 10);                       // 3DS
  put('dc_boot.bin', 2 * 1024 * 1024);           // Dreamcast (pas d'émulateur configuré)
  put('hasard.bin', 512 * 1024);                 // ignoré : nom inconnu
  const ex2 = path.join(tmp, 'ex-emus');
  const exe = (rel) => { const p = path.join(ex2, rel); touch(p); return p; };
  const loc = createLocations(sysDirs(path.join(tmp, 'ex-home')));
  const opts = { locations: loc };
  const emus2 = [
    { name: 'DuckStation', exe: exe('ds/duckstation-qt-x64-ReleaseLTCG.exe') },
    { name: 'PCSX2', exe: exe('pcsx2/pcsx2-qt.exe') },
    { name: 'Cemu', exe: exe('cemu/Cemu.exe') },
    { name: 'Azahar / Citra', exe: exe('azahar/azahar.exe') },
  ];
  // Installations portables, comme celles du launcher
  touch(path.join(ex2, 'ds', 'portable.txt'));
  touch(path.join(ex2, 'pcsx2', 'portable.ini'));
  fs.mkdirSync(path.join(ex2, 'cemu', 'portable'));
  fs.mkdirSync(path.join(ex2, 'azahar', 'user'));
  const plan = extras.planExtras(x, emus2, opts);
  const by = Object.fromEntries(plan.map((i) => [i.name, i]));
  assert.equal(plan.length, 5, 'hasard.bin ignoré');
  assert.equal(by['scph5501.bin'].dest, path.join(ex2, 'ds', 'bios', 'scph5501.bin'));
  assert.equal(by['scph70012.bin'].dest, path.join(ex2, 'pcsx2', 'bios', 'scph70012.bin'));
  assert.equal(by['keys.txt'].dest, path.join(ex2, 'cemu', 'portable', 'keys.txt'), 'Cemu portable');
  assert.equal(by['aes_keys.txt'].dest, path.join(ex2, 'azahar', 'user', 'sysdata', 'aes_keys.txt'));
  assert.equal(by['dc_boot.bin'].status, 'no-emulator');
  const res = await extras.applyExtras(plan);
  assert.equal(res.copied.length, 4);
  assert.ok(fs.existsSync(by['aes_keys.txt'].dest));
  const again = extras.planExtras(x, emus2, opts);
  assert.ok(again.filter((i) => i.status !== 'no-emulator').every((i) => i.status === 'same'), 'rien à refaire');
  fs.writeFileSync(by['keys.txt'].dest, 'autre contenu');
  assert.equal(extras.planExtras(x, emus2, opts).find((i) => i.name === 'keys.txt').status, 'exists', 'jamais écrasé');

  // Dépendances manquantes (après la copie : PS1, PS2, Cemu, Azahar sont complets)
  assert.deepEqual(emus2.flatMap((e) => extras.missingDependencies(e, opts)), []);
  const flycast = { name: 'Flycast', exe: exe('flycast/flycast.exe') };
  const miss = extras.missingDependencies(flycast, opts);
  assert.equal(miss.length, 1);
  assert.equal(miss[0].label, 'BIOS Dreamcast');
  assert.equal(miss[0].dest, path.join(ex2, 'flycast', 'data'), 'Flycast jamais lancé : data\\ à côté de lui');
  assert.deepEqual(extras.missingDependencies({ name: 'Flycast', exe: path.join(ex2, 'absent', 'flycast.exe') }, opts), [], 'exécutable introuvable : déjà signalé ailleurs');
  fs.rmSync(path.join(ex2, 'azahar', 'user'), { recursive: true });
  assert.equal(extras.missingDependencies(emus2[3], opts)[0].label, 'Clés / fichiers système 3DS');
});

// --- BIOS & clés : émulateurs installés normalement (données dans AppData / Documents) ---
test(async () => {
  const home = path.join(tmp, 'std-home');
  const sys = sysDirs(home);
  const opts = { locations: createLocations(sys) };
  const src = path.join(tmp, 'std-src');
  const put = (rel, size = 10) => { const p = path.join(src, rel); fs.mkdirSync(path.dirname(p), { recursive: true }); fs.writeFileSync(p, Buffer.alloc(size, 1)); };
  put('prod.keys'); put('aes_keys.txt'); put('scph5501.bin', 512 * 1024);
  const dir = path.join(tmp, 'std-emus');
  const exe = (rel) => { const p = path.join(dir, rel); touch(p); return p; };
  const eden = { name: 'Eden', exe: exe('eden/eden.exe') };
  const ryu = { name: 'Ryujinx', exe: exe('ryu/Ryujinx.exe') };
  const citra = { name: 'Citra', exe: exe('citra/citra-qt.exe') };
  const ds = { name: 'DuckStation', exe: exe('ds/duckstation-qt-x64-ReleaseLTCG.exe') };
  fs.mkdirSync(path.join(sys.appdata, 'Citra'), { recursive: true }); // Citra déjà lancé : ses données existent

  const plan = extras.planExtras(src, [eden, ryu, citra, ds], opts);
  const dest = (rule) => plan.find((i) => i.rule === rule).dest;
  assert.equal(dest('switch-keys-yuzu'), path.join(sys.appdata, 'eden', 'keys', 'prod.keys'), 'Eden jamais lancé : son dossier AppData');
  assert.equal(dest('switch-keys-ryujinx'), path.join(sys.appdata, 'Ryujinx', 'system', 'prod.keys'));
  assert.equal(dest('3ds-keys'), path.join(sys.appdata, 'Citra', 'sysdata', 'aes_keys.txt'), 'le dossier AppData qui existe déjà');
  assert.equal(dest('ps1-bios'), path.join(sys.documents, 'DuckStation', 'bios', 'scph5501.bin'));
  assert.equal(extras.missingDependencies(eden, opts).find((m) => m.label === 'Clés Switch').dest, path.join(sys.appdata, 'eden', 'keys'));

  const res = await extras.applyExtras(plan);
  assert.equal(res.failed.length, 0, JSON.stringify(res.failed));
  assert.ok(fs.existsSync(path.join(sys.appdata, 'eden', 'keys', 'prod.keys')));
  // Aucun marqueur portable créé à côté des exécutables : l'émulateur garde ses données dans AppData
  assert.equal(fs.existsSync(path.join(dir, 'eden', 'user')), false, 'pas de dossier user pour Eden');
  assert.equal(fs.existsSync(path.join(dir, 'ryu', 'portable')), false, 'pas de dossier portable pour Ryujinx');
  assert.equal(fs.existsSync(path.join(dir, 'citra', 'user')), false, 'pas de dossier user pour Citra');
  assert.ok(!extras.missingDependencies(eden, opts).some((m) => m.label === 'Clés Switch'), 'clés trouvées dans AppData');
});

// --- Émulateur ajouté à la main alors qu'il est déjà installé par le launcher ---
{
  const root = path.join(tmp, 'inst');
  const installedDolphin = { id: 'a', name: 'Dolphin', exe: path.join(root, 'dolphin', 'Dolphin.exe'), args: '-b -e "{rom}"', systems: ['gamecube', 'wii'] };
  const store2 = createStore(memoryAdapter(), { emulators: [installedDolphin], defaults: {}, stats: {}, installed: { dolphin: { dir: path.join(root, 'dolphin') } } });
  const reg2 = createRegistry(store2);

  // 1) entrée manuelle ailleurs sur le disque, avec des réglages perso
  const manual = reg2.addBlank();
  reg2.update(manual.id, { name: 'Mon Dolphin', exe: 'D:\\Jeux\\Dolphin\\Dolphin.exe', args: '-e "{rom}" --config Dolphin.Display.Fullscreen=True', systems: ['gamecube', 'wii', 'ps2'] });
  reg2.setDefault('wii', manual.id);
  const r = reg2.importIfInstalled(manual.id);
  assert.equal(r.into.id, 'a');
  const emus = store2.data.emulators;
  assert.equal(emus.length, 1, 'pas de doublon');
  assert.equal(emus[0].name, 'Dolphin', 'le nom installé est gardé');
  assert.equal(emus[0].args, '-e "{rom}" --config Dolphin.Display.Fullscreen=True', 'arguments importés');
  assert.deepEqual(emus[0].systems, ['gamecube', 'wii', 'ps2'], 'consoles fusionnées');
  assert.equal(store2.data.defaults.wii, 'a', 'défaut repointé vers l\'installé');

  // 2) un émulateur qui n'est pas installé par le launcher reste une entrée à part
  const other = reg2.addBlank();
  reg2.update(other.id, { exe: 'D:\\Jeux\\PCSX2\\pcsx2-qt.exe' });
  assert.equal(reg2.importIfInstalled(other.id), null);
  assert.equal(store2.data.emulators.length, 2);

  // 3) « Détecter dans un dossier » : même fusion, sans doublon
  const det = reg2.addDetected([{ id: 'z', name: 'Dolphin', exe: 'E:\\Emus\\Dolphin.exe', args: '-b -e "{rom}"', systems: ['gamecube', 'wii'] }]);
  assert.equal(det.added.length, 0);
  assert.equal(det.merged[0].into, 'Dolphin');
  assert.equal(store2.data.emulators.length, 2);
}

// --- Import des réglages / sauvegardes d'un autre émulateur ---
{
  const base = path.join(tmp, 'import');
  const w = (rel, txt) => { const p = path.join(base, rel); fs.mkdirSync(path.dirname(p), { recursive: true }); fs.writeFileSync(p, txt); };
  // ancien Dolphin (portable) avec réglages et carte mémoire
  w('ancien/Dolphin.exe', '');
  w('ancien/User/Config/Dolphin.ini', 'mes reglages');
  w('ancien/User/Config/GFX.ini', 'gfx');
  w('ancien/User/GC/carte.raw', 'sauvegarde');
  // Dolphin installé par le launcher : un Dolphin.ini par défaut déjà présent, GFX.ini identique
  w('neuf/Dolphin.exe', '');
  w('neuf/User/Config/Dolphin.ini', 'reglages par defaut');
  w('neuf/User/Config/GFX.ini', 'gfx');
  const target = { name: 'Dolphin', exe: path.join(base, 'neuf', 'Dolphin.exe') };
  const source = path.join(base, 'ancien');

  assert.ok(userdata.canImport(target));
  assert.ok(!userdata.canImport({ name: 'Mesen', exe: 'C:\\x\\Mesen.exe' }));
  const plan = userdata.planImport(target, source);
  assert.ok(plan.ok);
  const cfg = plan.items.find((i) => i.id === 'Config');
  assert.deepEqual([cfg.files.new, cfg.files.diff, cfg.files.same], [0, 1, 1]);
  assert.equal(plan.items.find((i) => i.id === 'GC').files.new, 1);
  assert.equal(fs.existsSync(path.join(base, 'neuf', 'User', 'GC')), false, "l'aperçu ne copie rien");

  // sans « remplacer » : la sauvegarde est copiée, le réglage différent est gardé tel quel
  let r = userdata.applyImport(target, source, { ids: ['Config', 'GC'], replaceIds: [] });
  assert.equal(r.copied, 1);
  assert.equal(fs.readFileSync(path.join(base, 'neuf/User/Config/Dolphin.ini'), 'utf8'), 'reglages par defaut', 'jamais écrasé sans accord');
  assert.equal(fs.readFileSync(path.join(base, 'neuf/User/GC/carte.raw'), 'utf8'), 'sauvegarde');

  // avec « remplacer » : réglages importés, ancien fichier sauvegardé
  r = userdata.applyImport(target, source, { ids: ['Config'], replaceIds: ['Config'] });
  assert.equal(r.replaced, 1);
  assert.equal(fs.readFileSync(path.join(base, 'neuf/User/Config/Dolphin.ini'), 'utf8'), 'mes reglages');
  const baks = fs.readdirSync(path.join(base, 'neuf/User/Config')).filter((f) => f.endsWith('.bak-launcher'));
  assert.equal(baks.length, 1);
  assert.equal(fs.readFileSync(path.join(base, 'neuf/User/Config', baks[0]), 'utf8'), 'reglages par defaut', "l'ancien fichier est conservé");

  // même dossier source et destination : refusé
  const self = userdata.planImport(target, path.join(base, 'neuf'));
  assert.ok(!self.ok || !self.srcRoot.startsWith(path.join(base, 'neuf')), 'la destination n est jamais sa propre source');
}

// --- Firmware Switch + BIOS DS ---
test(async () => {
  const base = path.join(tmp, 'fw');
  const put = (rel, size = 4) => { const p = path.join(base, rel); fs.mkdirSync(path.dirname(p), { recursive: true }); fs.writeFileSync(p, Buffer.alloc(size, 7)); };
  const emusDir = path.join(base, 'emus');
  const yuzu = { name: 'Eden', exe: path.join(emusDir, 'eden', 'eden.exe') };
  const ryu = { name: 'Ryujinx', exe: path.join(emusDir, 'ryu', 'Ryujinx.exe') };
  const melon = { name: 'melonDS', exe: path.join(emusDir, 'melon', 'melonDS.exe') };
  for (const e of [yuzu, ryu, melon]) put(path.relative(base, e.exe));
  fs.mkdirSync(path.join(emusDir, 'eden', 'user')); // Eden portable
  const opts = { locations: createLocations(sysDirs(path.join(base, 'home'))) };

  // 1) firmware en zip (créé avec 7-Zip)
  put('src/zipcontent/aaaa.nca'); put('src/zipcontent/bbbb.cnmt.nca'); put('src/zipcontent/cccc.nca');
  const sevenZip = require('7zip-bin').path7za;
  const zip = path.join(base, 'src', 'Firmware 19.0.1.zip');
  const z = spawnSync(sevenZip, ['a', zip, path.join(base, 'src', 'zipcontent', '*')], { cwd: path.join(base, 'src') });
  assert.equal(z.status, 0, 'zip de test créé');
  put('src/bios9.bin', 4096); put('src/firmware.bin', 262144);

  const plan = extras.planExtras(path.join(base, 'src'), [yuzu, ryu, melon], opts);
  const fwYuzu = plan.find((i) => i.rule === 'switch-firmware-yuzu');
  assert.equal(fwYuzu.status, 'new');
  assert.equal(fwYuzu.dest, path.join(emusDir, 'eden', 'user', 'nand', 'system', 'Contents', 'registered'));
  assert.equal(plan.find((i) => i.rule === 'switch-firmware-ryujinx').status, 'manual', 'Ryujinx : installation depuis son menu');
  assert.equal(plan.filter((i) => i.rule === 'nds-bios').length, 2, 'bios9.bin + firmware.bin vers melonDS');
  assert.equal(fs.existsSync(fwYuzu.dest), false, "l'aperçu ne copie rien");

  const res = await extras.applyExtras(plan);
  assert.equal(res.failed.length, 0, JSON.stringify(res.failed));
  assert.deepEqual(fs.readdirSync(fwYuzu.dest).sort(), ['aaaa.nca', 'bbbb.cnmt.nca', 'cccc.nca']);
  assert.ok(fs.existsSync(path.join(emusDir, 'melon', 'firmware.bin')));
  assert.equal(fs.existsSync(path.join(emusDir, 'ryu', 'portable')), false, 'Ryujinx : rien copié');

  // 2) dossier de .nca (>= 50 fichiers)
  for (let i = 0; i < 55; i++) put(`src2/Firmware/${i}.nca`);
  const plan2 = extras.planExtras(path.join(base, 'src2'), [yuzu], opts);
  const fw2 = plan2.filter((i) => i.rule === 'switch-firmware-yuzu');
  assert.equal(fw2.length, 1);
  assert.equal(fw2[0].kind, 'dir');
  await extras.applyExtras(plan2);
  assert.equal(fs.readdirSync(fwYuzu.dest).length, 3 + 55);
  assert.equal(extras.planExtras(path.join(base, 'src2'), [yuzu], opts).find((i) => i.rule === 'switch-firmware-yuzu').status, 'same', 'déjà installé');

  // 3) dépendances manquantes : Ryujinx sans firmware, melonDS jamais signalé
  const miss = extras.missingDependencies(ryu, opts);
  assert.ok(miss.some((m) => m.label === 'Firmware Switch' && /Installer le firmware/.test(m.how)));
  assert.deepEqual(extras.missingDependencies(melon, opts), []);
  assert.ok(!extras.missingDependencies(yuzu, opts).some((m) => m.label === 'Firmware Switch'), 'Eden a son firmware');
});

// --- Nom et image personnalisés d'un jeu ---
{
  const covers = path.join(tmp, 'mes-covers');
  const store3 = createStore(memoryAdapter(), {});
  const meta = createGameMeta(store3, covers);
  const rom = 'C:\\ROMs\\Zelda.sfc';
  const img1 = path.join(tmp, 'a.png'); fs.writeFileSync(img1, 'png1');
  const img2 = path.join(tmp, 'b.jpg'); fs.writeFileSync(img2, 'jpg2');

  meta.setName(rom, '  Zelda : A Link to the Past  ');
  assert.equal(store3.data.overrides[rom].name, 'Zelda : A Link to the Past', 'nom nettoyé');
  meta.setCover(rom, img1);
  const first = store3.data.overrides[rom].coverFile;
  assert.ok(first.startsWith(covers) && fs.readFileSync(first, 'utf8') === 'png1', 'image copiée dans le dossier du launcher');
  assert.ok(store3.data.overrides[rom].cover.startsWith('file:'));
  meta.setCover(rom, img2);
  assert.equal(fs.existsSync(first), false, "l'ancienne image est supprimée");
  assert.throws(() => meta.setCover(rom, path.join(tmp, 'x.txt')), /Image non reconnue/);

  meta.clearCover(rom);
  assert.equal(store3.data.overrides[rom].cover, undefined);
  assert.equal(fs.readdirSync(covers).length, 0, 'plus aucun fichier image');
  meta.setName(rom, '');
  assert.equal(store3.data.overrides[rom], undefined, 'plus aucune personnalisation : entrée supprimée');
  assert.ok(fs.existsSync(img1), "l'image d'origine de l'utilisateur n'est jamais touchée");
}

// --- Noms propres ---
{
  const { cleanName } = require('../lib/scanner');
  assert.equal(cleanName('Super Mario World (USA) (Rev 1) [!]'), 'Super Mario World');
  assert.equal(cleanName('Legend of Zelda, The - A Link to the Past (USA)'), 'The Legend of Zelda - A Link to the Past');
  assert.equal(cleanName('Roi Lion, Le (France)'), 'Le Roi Lion');
  assert.equal(cleanName('Mario_Kart__64'), 'Mario Kart 64');
  assert.equal(cleanName('(USA)'), '(USA)', 'jamais de nom vide');

  const dup = path.join(tmp, 'dups');
  touch(path.join(dup, 'Sonic (USA).md')); touch(path.join(dup, 'Sonic (Europe).md')); touch(path.join(dup, 'Alex Kidd (USA).sms'));
  const names = scanLibrary([{ path: dup, system: 'auto' }]).games.map((g) => g.name).sort();
  assert.deepEqual(names, ['Alex Kidd', 'Sonic (Europe)', 'Sonic (USA)'], 'doublons distingués, les autres inchangés');
  const dupGames = scanLibrary([{ path: dup, system: 'auto' }]).games;
  const sonics = dupGames.filter((g) => g.groupTitle === 'Sonic');
  assert.equal(sonics.length, 2, 'les deux versions partagent un groupe');
  assert.equal(sonics[0].group, sonics[1].group);
  assert.deepEqual(sonics.map((g) => g.versionLabel).sort(), ['Europe', 'USA']);
  assert.ok(!dupGames.find((g) => g.name === 'Alex Kidd').group, 'jeu seul : pas de groupe');
}

// --- Favoris ---
{
  const store4 = createStore(memoryAdapter(), {});
  const meta = createGameMeta(store4, path.join(tmp, 'covers-fav'));
  const rom = 'C:\ROMs\Mario.sfc';
  assert.equal(meta.toggleFavorite(rom), true);
  assert.equal(store4.data.favorites[rom], true, 'ajouté aux favoris');
  assert.equal(meta.toggleFavorite(rom), false);
  assert.equal(store4.data.favorites[rom], undefined, 'retiré des favoris');
  assert.equal(meta.toggleFavorite(rom, true), true);
  assert.equal(meta.toggleFavorite(rom, true), true, 'idempotent');
}

// --- Ajout d'un jeu à la liste de l'émulateur (réglages par jeu) ---
{
  const gl = require('../lib/gamelists');
  const E = gl.edits;
  const g = { rom: 'D:\\ROMs\\GC\\Zelda.rvz', dir: 'D:\\ROMs\\GC' };

  // Dolphin : section absente -> créée ; second appel -> déjà présent
  let t = E.dolphin('[Analytics]\r\nID = 1\r\n', g);
  assert.match(t, /\[General\]\r\nISOPaths = 1\r\nISOPath0 = D:\/ROMs\/GC/);
  assert.equal(E.dolphin(t, g), null);
  t = E.dolphin('[General]\nISOPaths = 1\nISOPath0 = E:/Wii\nRecursiveISOPaths = False\n[Core]\nX = 1\n', g);
  assert.match(t, /ISOPath0 = E:\/Wii\nRecursiveISOPaths = False\nISOPaths = 2\nISOPath1 = D:\/ROMs\/GC\n\[Core\]/);
  assert.equal(E.dolphin('[General]\nISOPath0 = D:/ROMs\nRecursiveISOPaths = True\n', g), null, 'dossier parent récursif');

  // PCSX2 / DuckStation
  t = E.gameListPaths('[Main]\nA = 1\n\n[GameList]\nRecursivePaths = E:\\PS2\n\n[UI]\nB = 2\n', g);
  assert.match(t, /RecursivePaths = E:\\PS2\nPaths = D:\\ROMs\\GC\n\n\[UI\]/);
  assert.equal(E.gameListPaths(t, g), null);
  assert.equal(E.gameListPaths('[GameList]\nRecursivePaths = D:\\ROMs\n', g), null);

  // PPSSPP : le jeu passe en tête des récents
  t = E.ppsspp('[Recent]\nFileName0 = E:/a.iso\nFileName1 = E:/b.iso\n[Other]\n', g);
  assert.match(t, /\[Recent\]\nFileName0 = D:\/ROMs\/GC\/Zelda\.rvz\nFileName1 = E:\/a\.iso\nFileName2 = E:\/b\.iso\n\[Other\]/);
  assert.equal(E.ppsspp(t, g), null);

  // Cemu : <GamePaths/> vide, puis avec entrées ; jeu en dossier (code/*.rpx)
  const wiiu = { rom: 'D:\\ROMs\\cemu\\BOTW & co\\code\\U-King.rpx' };
  wiiu.dir = gl.gameDir(wiiu.rom);
  assert.equal(wiiu.dir, 'D:\\ROMs\\cemu');
  t = E.cemu('<content>\n    <RecentNFCFiles/>\n    <GamePaths/>\n    <GameCache/>\n</content>\n', wiiu);
  assert.match(t, /    <GamePaths>\n        <Entry>D:\/ROMs\/cemu<\/Entry>\n    <\/GamePaths>\n    <GameCache\/>/);
  assert.equal(E.cemu(t, wiiu), null);
  t = E.cemu(t, { dir: 'E:\\A&B' });
  assert.match(t, /<Entry>D:\/ROMs\/cemu<\/Entry>\n        <Entry>E:\/A&amp;B<\/Entry>/);
  assert.equal(E.cemu(t, { dir: 'E:\\A&B' }), null, 'les & sont relus correctement');

  // Azahar / Yuzu (Qt)
  const qt = '[UI]\nPaths\\gamedirs\\size=2\nX=1\nPaths\\gamedirs\\1\\path=SDMC\nPaths\\gamedirs\\1\\deep_scan=false\nPaths\\gamedirs\\2\\path=E:/Switch\nPaths\\gamedirs\\2\\deep_scan=true\nY=2\n[Web]\n';
  t = E.qtGameDirs(qt, g);
  assert.match(t, /Paths\\gamedirs\\size=3\n/);
  assert.match(t, /deep_scan=true\nPaths\\gamedirs\\3\\path=D:\/ROMs\/GC\nPaths\\gamedirs\\3\\deep_scan\\default=true\n.*\nPaths\\gamedirs\\3\\expanded\\default=true\nPaths\\gamedirs\\3\\expanded=true\nY=2/);
  assert.equal(E.qtGameDirs(t, g), null);
  assert.equal(E.qtGameDirs(qt, { dir: 'E:\\Switch\\RPG' }), null, 'sous-dossier d\'un dossier parcouru en profondeur');

  // Ryujinx, Flycast
  t = E.ryujinx('{"version":50,"game_dirs":["E:\\\\NX"]}', g);
  assert.deepEqual(JSON.parse(t).game_dirs, ['E:\\NX', 'D:\\ROMs\\GC']);
  assert.equal(E.ryujinx(t, g), null);
  t = E.flycast('[config]\nDreamcast.ContentPath = E:\\DC\n', g);
  assert.match(t, /Dreamcast\.ContentPath = E:\\DC;D:\\ROMs\\GC/);
  assert.equal(E.flycast(t, g), null);

  // Bout en bout, sur de vrais fichiers. AppData et Documents pointent vers le dossier de test :
  // ne jamais toucher aux réglages des émulateurs installés sur la machine.
  const home = path.join(tmp, 'home');
  const env = { APPDATA: process.env.APPDATA, LOCALAPPDATA: process.env.LOCALAPPDATA, USERPROFILE: process.env.USERPROFILE, HOME: process.env.HOME };
  Object.assign(process.env, { APPDATA: path.join(home, 'Roaming'), LOCALAPPDATA: path.join(home, 'Local'), USERPROFILE: home, HOME: home });
  assert.ok(os.homedir().startsWith(tmp), 'dossier personnel isolé');
  const installedIni = path.join(home, 'Roaming', 'Dolphin Emulator', 'Config', 'Dolphin.ini');
  touch(installedIni);

  // Dolphin portable (portable.txt) : seul son propre fichier compte, pas celui d'une autre installation
  const dol = path.join(tmp, 'Dolphin-x64');
  touch(path.join(dol, 'Dolphin.exe'));
  touch(path.join(dol, 'portable.txt'));
  const ini = path.join(dol, 'User', 'Config', 'Dolphin.ini');
  const emu = { name: 'Dolphin', exe: path.join(dol, 'Dolphin.exe') };
  assert.equal(gl.addToGameList(emu, g.rom, { running: () => false }).status, 'noconfig', 'jamais de fichier créé');
  assert.equal(fs.existsSync(ini), false);
  assert.equal(fs.readFileSync(installedIni, 'utf8'), '', "l'autre installation n'est pas touchée");
  // Non portable : réglages dans AppData
  fs.rmSync(path.join(dol, 'portable.txt'));
  assert.equal(gl.settingsFile(emu), installedIni);
  touch(path.join(dol, 'portable.txt'));
  fs.mkdirSync(path.dirname(ini), { recursive: true });
  fs.writeFileSync(ini, '[Analytics]\nID = 1\n');
  assert.equal(gl.addToGameList(emu, g.rom, { running: () => true }).status, 'running');
  assert.equal(fs.readFileSync(ini, 'utf8'), '[Analytics]\nID = 1\n', 'rien écrit si l\'émulateur tourne');
  const added = gl.addToGameList(emu, g.rom, { running: () => false });
  assert.equal(added.status, 'added');
  assert.match(added.hint, /Propriétés/);
  assert.match(fs.readFileSync(ini, 'utf8'), /ISOPath0 = D:\/ROMs\/GC/);
  assert.equal(fs.readFileSync(`${ini}.bak-launcher`, 'utf8'), '[Analytics]\nID = 1\n', 'ancien fichier gardé');
  assert.equal(gl.addToGameList(emu, g.rom, { running: () => true }).status, 'present');
  assert.equal(gl.addToGameList({ name: 'melonDS', exe: 'C:\\x\\melonDS.exe' }, g.rom).status, 'unsupported');

  // Ouverture directe de la fenêtre du jeu dans l'émulateur (uiauto.ps1)
  assert.ok(gl.canOpenInEmulator({ exe: 'C:\\x\\Cemu.exe' }, 'graphicPacks'));
  assert.ok(gl.canOpenInEmulator({ exe: 'C:\\x\\Cemu.exe' }, 'settings'));
  assert.ok(gl.canOpenInEmulator({ exe: 'C:\\x\\suyu.exe' }) && gl.canOpenInEmulator({ exe: 'C:\\x\\azahar.exe' }));
  assert.ok(!gl.canOpenInEmulator({ exe: 'C:\\x\\suyu.exe' }, 'graphicPacks'), 'packs graphiques : Cemu seulement');
  assert.ok(!gl.canOpenInEmulator(emu), 'Dolphin : pas encore');
  const ps1 = fs.readFileSync(path.join(__dirname, '..', 'lib', 'uiauto.ps1'));
  assert.deepEqual([...ps1.subarray(0, 3)], [0xef, 0xbb, 0xbf], 'uiauto.ps1 en UTF-8 avec BOM (sinon Windows PowerShell lit mal les accents)');
  test(async () => {
    assert.equal((await gl.openInEmulator(emu, g.rom)).step, 'unsupported');
    if (process.platform !== 'win32') return;
    // Émulateur absent : le script répond proprement (JSON) au lieu de rester bloqué
    const r = await gl.openInEmulator({ exe: path.join(tmp, 'Cemu', 'Cemu.exe') }, g.rom, 'graphicPacks', { timeoutSec: 1 });
    assert.deepEqual([r.ok, r.step], [false, 'process'], JSON.stringify(r));
  });
  for (const [k, v] of Object.entries(env)) if (v === undefined) delete process.env[k]; else process.env[k] = v;
}

// --- Compte RetroAchievements connecté dans les émulateurs ---
{
  const ra = require('../lib/raconnect');
  const env = { APPDATA: process.env.APPDATA, LOCALAPPDATA: process.env.LOCALAPPDATA, USERPROFILE: process.env.USERPROFILE, HOME: process.env.HOME };
  const home = path.join(tmp, 'home-ra');
  Object.assign(process.env, { APPDATA: path.join(home, 'Roaming'), LOCALAPPDATA: path.join(home, 'Local'), USERPROFILE: home, HOME: home });

  // DuckStation : jeton chiffré, complété par des zéros jusqu'à 16 octets ; relisible avec la même clé seulement
  const tok = 'AbCdEf0123456789xyz';
  const enc = ra.duckstationEncrypt(tok, 'Joueur', true);
  assert.equal(Buffer.from(enc, 'base64').length, 32);
  assert.equal(ra.duckstationDecrypt(enc, 'Joueur', true), tok);
  assert.notEqual(ra.duckstationDecrypt(enc, 'Autre', true), tok, 'le pseudo sert de sel');
  const guid = () => '0f1e2d3c-aaaa-bbbb-cccc-0123456789ab';
  assert.notEqual(ra.duckstationEncrypt(tok, 'Joueur', false, guid), enc, 'hors mode portable, la machine compte aussi');
  assert.equal(ra.duckstationDecrypt(ra.duckstationEncrypt(tok, 'Joueur', false, guid), 'Joueur', false, guid), tok);

  // Faux émulateurs installés en mode portable
  const emuRoot = path.join(tmp, 'emus-ra');
  const mk = (dir, exe, files = {}) => {
    touch(path.join(emuRoot, dir, exe));
    for (const [f, c] of Object.entries(files)) { fs.mkdirSync(path.dirname(path.join(emuRoot, dir, f)), { recursive: true }); fs.writeFileSync(path.join(emuRoot, dir, f), c); }
    return { id: dir, name: dir, exe: path.join(emuRoot, dir, exe) };
  };
  const read = (dir, f) => fs.readFileSync(path.join(emuRoot, dir, f), 'utf8');
  const emus = [
    mk('ra', 'retroarch.exe', { 'retroarch.cfg': 'video_fullscreen = "false"\ncheevos_enable = "false"\n' }),
    { ...mk('ra', 'retroarch.exe'), id: 'ra-2' },                                        // 2e cœur, même exécutable
    mk('duck', 'duckstation-qt-x64-ReleaseLTCG.exe', { 'settings.ini': '[Main]\nA = 1\n\n[Cheevos]\nEnabled = false\n' }),
    mk('pcsx2', 'pcsx2-qt.exe', { 'portable.ini': '', 'inis/PCSX2.ini': '[UI]\nX = 1\n' }),
    mk('dolphin', 'Dolphin.exe', { 'portable.txt': '', 'User/Config/Dolphin.ini': '[General]\n' }),
    mk('ppsspp', 'PPSSPPWindows64.exe', { 'memstick/PSP/SYSTEM/ppsspp.ini': '[General]\nA = 1\n' }),
    mk('flycast', 'flycast.exe', { 'emu.cfg': '[config]\nrend.Resolution = 480\n' }),
    mk('cemu', 'Cemu.exe', { 'portable/settings.xml': '<content/>' }),               // pas de RetroAchievements
  ];
  touch(path.join(emuRoot, 'pcsx2b', 'pcsx2-qt.exe'));                                // jamais ouvert : pas de réglages
  touch(path.join(emuRoot, 'pcsx2b', 'portable.ini'));
  emus.push({ id: 'pcsx2b', exe: path.join(emuRoot, 'pcsx2b', 'pcsx2-qt.exe') });

  const store4 = createStore(memoryAdapter(), { emulators: emus });
  const protect = { encrypt: (s) => `chiffré:${Buffer.from(s).toString('hex')}`, decrypt: (s) => Buffer.from(s.slice(8), 'hex').toString() };
  const calls = [];
  const fakeFetch = async (url, opts) => {
    calls.push({ url, opts });
    const p = new URLSearchParams(opts.body);
    const ok = p.get('r') === 'login2' && p.get('u').toLowerCase() === 'joueur' && p.get('p') === 'secret';
    return { status: ok ? 200 : 401, json: async () => (ok ? { Success: true, User: 'Joueur', Token: tok } : { Success: false, Error: 'Invalid user/password combination.' }) };
  };
  let isOpen = () => false;
  const rc = ra.createRaConnect({ store: store4, protect, fetchImpl: fakeFetch, running: (exe) => isOpen(exe) });
  assert.deepEqual(rc.syncAll(), [], 'pas de compte : rien à faire');

  test(async () => {
    const bad = await rc.login('joueur', 'faux');
    assert.equal(bad.ok, false);
    assert.equal(bad.error, 'Pseudo ou mot de passe incorrect.');
    assert.equal(rc.status().connected, false);

    const r = await rc.login('joueur', 'secret');
    assert.equal(r.ok, true);
    assert.equal(r.user, 'Joueur', 'pseudo tel que renvoyé par le site');
    assert.equal(calls[1].opts.method, 'POST', 'mot de passe dans le corps de la requête, pas dans l\'adresse');
    assert.ok(!calls[1].url.includes('secret'));
    const saved = JSON.stringify(store4.data);
    assert.ok(!saved.includes('secret'), 'mot de passe jamais enregistré');
    assert.ok(!saved.includes(tok) && store4.data.raLogin.token.startsWith('chiffré:'), 'jeton enregistré chiffré');

    const st = Object.fromEntries(r.emulators.map((e) => [e.id, e.status]));
    assert.deepEqual(st, { ra: 'connected', duck: 'connected', pcsx2: 'connected', dolphin: 'connected', ppsspp: 'connected', flycast: 'connected', pcsx2b: 'noconfig' });
    assert.equal(r.emulators.filter((e) => e.name === 'RetroArch').length, 1, 'RetroArch une seule fois');

    assert.match(read('ra', 'retroarch.cfg'), /video_fullscreen = "false"\ncheevos_enable = "true"\n[\s\S]*cheevos_username = "Joueur"\ncheevos_token = "AbCdEf0123456789xyz"\ncheevos_password = ""/);
    const duck = read('duck', 'settings.ini');
    assert.match(duck, /\[Cheevos\]\nEnabled = true\nUsername = Joueur\nToken = (\S+)\nLoginTimestamp = \d+/);
    assert.equal(ra.duckstationDecrypt(duck.match(/Token = (\S+)/)[1], 'Joueur', true), tok, 'DuckStation portable : relisible');
    assert.match(read('pcsx2', 'inis/PCSX2.ini'), /\[Achievements\]\nEnabled = true\nUsername = Joueur\nToken = AbCdEf0123456789xyz\nLoginTimestamp = \d+/);
    assert.equal(read('dolphin', 'User/Config/RetroAchievements.ini'), '[Achievements]\nEnabled = True\nUsername = Joueur\nApiToken = AbCdEf0123456789xyz\n');
    assert.match(read('ppsspp', 'memstick/PSP/SYSTEM/ppsspp.ini'), /\[Achievements\]\nAchievementsEnable = True\nAchievementsUserName = Joueur/);
    assert.equal(read('ppsspp', 'memstick/PSP/SYSTEM/ppsspp_retroachievements.dat'), tok);
    assert.match(read('flycast', 'emu.cfg'), /\[achievements\]\nEnabled = yes\nUserName = Joueur\nToken = AbCdEf0123456789xyz/);
    assert.equal(read('duck', 'settings.ini.bak-launcher'), '[Main]\nA = 1\n\n[Cheevos]\nEnabled = false\n', 'ancien fichier gardé');
    assert.equal(read('cemu', 'portable/settings.xml'), '<content/>', 'émulateur sans RetroAchievements : pas touché');

    // Deuxième passage : rien n'est réécrit
    const before = read('duck', 'settings.ini');
    assert.ok(rc.syncAll().every((e) => ['already', 'noconfig'].includes(e.status)));
    assert.equal(read('duck', 'settings.ini'), before);

    // PCSX2 ouvert une première fois depuis : connecté au passage suivant, mais pas pendant qu'il tourne
    fs.mkdirSync(path.join(emuRoot, 'pcsx2b', 'inis'));
    fs.writeFileSync(path.join(emuRoot, 'pcsx2b', 'inis', 'PCSX2.ini'), '[UI]\n');
    isOpen = (exe) => exe.includes('pcsx2b');
    assert.equal(rc.sync(emus.at(-1)).status, 'running');
    assert.equal(read('pcsx2b', 'inis/PCSX2.ini'), '[UI]\n');
    isOpen = () => false;
    assert.equal(rc.sync(emus.at(-1)).status, 'connected');

    // Déjà connecté à ce compte dans l'émulateur lui-même (PCSX2 a rangé le jeton ailleurs) : on n'y touche pas
    fs.writeFileSync(path.join(emuRoot, 'pcsx2b', 'inis', 'PCSX2.ini'), '[Achievements]\nUsername = joueur\nLoginTimestamp = 1\n');
    assert.equal(rc.sync(emus.at(-1)).status, 'already');
    // Connecté à un autre compte : remplacé par le compte du launcher
    fs.writeFileSync(path.join(emuRoot, 'flycast', 'emu.cfg'), '[achievements]\nEnabled = yes\nUserName = Autre\nToken = zzz\n');
    assert.equal(rc.sync(emus.find((e) => e.id === 'flycast')).status, 'connected');
    assert.match(read('flycast', 'emu.cfg'), /UserName = Joueur\nToken = AbCdEf0123456789xyz/);

    rc.logout();
    assert.equal(rc.status().connected, false);
    assert.equal(rc.sync(emus[0]), null);
    for (const [k, v] of Object.entries(env)) if (v === undefined) delete process.env[k]; else process.env[k] = v;
  });
}

// --- Dossier de sauvegarde d'un jeu ---
{
  const sf = require('../lib/savefolder');
  const crypto = require('crypto');
  const env = { APPDATA: process.env.APPDATA, LOCALAPPDATA: process.env.LOCALAPPDATA, USERPROFILE: process.env.USERPROFILE, HOME: process.env.HOME };
  const home = path.join(tmp, 'home-saves');
  Object.assign(process.env, { APPDATA: path.join(home, 'Roaming'), LOCALAPPDATA: path.join(home, 'Local'), USERPROFILE: home, HOME: home });
  const S = (...a) => path.join(tmp, 'sv', ...a);
  const put = (f, data = 'x') => { fs.mkdirSync(path.dirname(f), { recursive: true }); fs.writeFileSync(f, data); return f; };
  const emu = (dir, exe, extra = {}) => ({ name: exe, exe: put(S(dir, exe)), ...extra });

  // Cemu (portable) : mlc01/usr/save/<titre>/user ; jeu en dossier (meta.xml) et .wua (noms en fin d'archive)
  const cemu = emu('cemu', 'Cemu.exe');
  put(S('cemu', 'portable', 'settings.xml'), '<content><mlc_path></mlc_path></content>');
  const rpx = put(S('roms', 'BOTW', 'code', 'U-King.rpx'));
  put(S('roms', 'BOTW', 'meta', 'meta.xml'), '<menu><title_id type="hexBinary" length="8">00050000101C9500</title_id></menu>');
  const botwSave = S('cemu', 'portable', 'mlc01', 'usr', 'save', '00050000', '101c9500', 'user');
  fs.mkdirSync(path.join(botwSave, '80000001'), { recursive: true });
  assert.deepEqual(sf.findSave(cemu, rpx), { path: botwSave, file: false, exact: true });
  const wua = put(S('roms', 'TP HD.wua'), Buffer.concat([Buffer.alloc(5000), Buffer.from('0005000e1019e600_v81\0' + '000500001019e600_v81\0')]));
  assert.equal(sf.wiiuTitleId(wua), '000500001019e600', 'le jeu, pas sa mise à jour');
  const tp = sf.findSave(cemu, wua);
  assert.deepEqual([tp.exact, tp.reason, tp.path], [false, 'nosave', S('cemu', 'portable', 'mlc01', 'usr', 'save', '00050000')], 'pas encore de sauvegarde : dossier le plus proche');

  // RetroArch : saves/<cœur>/<rom>.srm (« :\saves » = dossier de RetroArch)
  const raArgs = '-L "{emudir}\\cores\\mgba_libretro.dll" -f "{rom}"';
  const ra = emu('ra', 'retroarch.exe', { args: raArgs });
  put(S('ra', 'retroarch.cfg'), 'savefile_directory = ":\\saves"\nsort_savefiles_enable = "true"\n');
  put(S('ra', 'info', 'mgba_libretro.info'), 'corename = "mGBA"\n');
  const leaf = put(S('roms', 'Pokémon Vert Feuille.gba'));
  const srm = put(S('ra', 'saves', 'mGBA', 'Pokémon Vert Feuille.srm'));
  assert.deepEqual(sf.findSave(ra, leaf), { path: srm, file: true, exact: true });
  const rouge = put(S('roms', 'Pokémon Rouge Feu.gba'));
  assert.deepEqual(sf.findSave(ra, rouge), { path: S('ra', 'saves', 'mGBA'), file: false, exact: false, reason: 'nosave' });

  // melonDS et émulateur inconnu : .sav à côté de la ROM
  const nds = put(S('roms', 'Platine.nds'));
  const melon = emu('melon', 'melonDS.exe');
  assert.deepEqual([sf.findSave(melon, nds).path, sf.findSave(melon, nds).reason], [S('roms'), 'nosave']);
  const sav = put(S('roms', 'Platine.sav'));
  assert.deepEqual(sf.findSave(melon, nds), { path: sav, file: true, exact: true });
  assert.deepEqual(sf.findSave(emu('mgba', 'mgba.exe'), nds), { path: sav, file: true, exact: true });
  assert.match(sf.findSave(emu('mgba', 'mgba.exe'), leaf).error, /ne sais pas/);

  // Yuzu et forks (portable) : identifiant dans le nom, dans le ticket d'un .nsp, ou dans l'en-tête NCA (prod.keys)
  const suyu = emu('suyu', 'suyu.exe');
  put(S('suyu', 'user', 'config', 'qt-config.ini'), '[Data%20Storage]\n');
  const users = S('suyu', 'user', 'nand', 'user', 'save', '0000000000000000', '6B1780ACE5A42A59A2729883815FC137');
  fs.mkdirSync(path.join(users, '0100B3F000BE2000'), { recursive: true });
  const pokken = put(S('roms', 'Pokken [0100b3f000be2000][v0].nsp'));
  assert.deepEqual(sf.findSave(suyu, pokken), { path: path.join(users, '0100B3F000BE2000'), file: false, exact: true });
  const pfs0 = (files) => { // en-tête PFS0 : [{ name, data }]
    const names = Buffer.from(files.map((f) => f.name + '\0').join(''), 'latin1');
    const strs = Buffer.concat([names, Buffer.alloc((16 - (names.length % 16)) % 16)]);
    const h = Buffer.alloc(16 + files.length * 0x18);
    h.write('PFS0', 0, 'latin1'); h.writeUInt32LE(files.length, 4); h.writeUInt32LE(strs.length, 8);
    let off = 0, no = 0;
    files.forEach((f, i) => { h.writeBigUInt64LE(BigInt(off), 16 + i * 0x18); h.writeBigUInt64LE(BigInt(f.data.length), 24 + i * 0x18); h.writeUInt32LE(no, 32 + i * 0x18); off += f.data.length; no += f.name.length + 1; });
    return Buffer.concat([h, strs, ...files.map((f) => f.data)]);
  };
  assert.deepEqual(sf.switchTitleIds(put(S('roms', 'ticket.nsp'), pfs0([{ name: '01006a800016e0000000000000000005.tik', data: Buffer.alloc(0x40) }]))), ['01006A800016E000']);
  const key = crypto.randomBytes(32);
  put(S('suyu', 'user', 'keys', 'prod.keys'), `header_key_source = ${'00'.repeat(32)}\nheader_key = ${key.toString('hex')}\n`);
  const plain = Buffer.alloc(0x200); plain.write('NCA3', 0, 'latin1'); plain.writeBigUInt64LE(0x01000b900d8b0800n, 0x10); // mise à jour du jeu
  const iv = Buffer.alloc(16); iv.writeUInt32BE(1, 12);
  const c = crypto.createCipheriv('aes-128-xts', key, iv);
  const nca = Buffer.concat([crypto.randomBytes(0x200), c.update(plain), c.final(), Buffer.alloc(0x800)]);
  const cadence = put(S('roms', 'Cadence of Hyrule.nsp'), pfs0([{ name: 'a1b2c3.nca', data: nca }]));
  fs.mkdirSync(path.join(users, '01000B900D8B0000'), { recursive: true });
  assert.deepEqual(sf.findSave(suyu, cadence), { path: path.join(users, '01000B900D8B0000'), file: false, exact: true }, 'NCA déchiffré, identifiant du jeu de base');
  assert.deepEqual(sf.findSave(suyu, put(S('roms', 'Autre [0100aaaa00000000].nsp'))), { path: users, file: false, exact: false, reason: 'nosave' });

  // Azahar (portable) : sdmc/…/title/00040000/<id>/data, identifiant dans l'en-tête NCSD
  const aza = emu('aza', 'azahar.exe');
  const ncsd = Buffer.alloc(0x200); ncsd.write('NCSD', 0x100, 'latin1'); ncsd.writeBigUInt64LE(0x0004000000055d00n, 0x108);
  const x3ds = put(S('roms', 'Pokémon X.3ds'), ncsd);
  const azaSave = S('aza', 'user', 'sdmc', 'Nintendo 3DS', '0'.repeat(32), '0'.repeat(32), 'title', '00040000', '00055d00', 'data');
  fs.mkdirSync(azaSave, { recursive: true });
  assert.deepEqual(sf.findSave(aza, x3ds), { path: azaSave, file: false, exact: true });

  // Dolphin (portable) : Wii = Wii/title/00010000/<id en hex>/data ; GameCube = fichier .gci ou carte mémoire commune
  const dol = emu('dol', 'Dolphin.exe');
  put(S('dol', 'portable.txt'), '');
  const wiiIso = Buffer.alloc(0x40); wiiIso.write('RSBE01', 0, 'latin1'); wiiIso.writeUInt32BE(0x5d1c9ea3, 0x18);
  const wiiSave = S('dol', 'User', 'Wii', 'title', '00010000', '52534245', 'data');
  fs.mkdirSync(wiiSave, { recursive: true });
  assert.deepEqual(sf.findSave(dol, put(S('roms', 'Brawl.iso'), wiiIso)), { path: wiiSave, file: false, exact: true });
  const gc = Buffer.alloc(0x40); gc.write('GALE01', 0, 'latin1');
  const gcRom = put(S('roms', 'Melee.iso'), gc);
  const raw = put(S('dol', 'User', 'GC', 'MemoryCardA.USA.raw'));
  assert.deepEqual(sf.findSave(dol, gcRom), { path: raw, file: true, exact: false, reason: 'shared' });
  const gci = put(S('dol', 'User', 'GC', 'USA', 'Card A', '01-GALE-SuperSmashBros0110290334.gci'));
  assert.deepEqual(sf.findSave(dol, gcRom), { path: gci, file: true, exact: true });

  // PCSX2 : carte mémoire commune ; DuckStation : carte par jeu, au nom du jeu
  const ps2 = emu('ps2', 'pcsx2-qt.exe');
  put(S('ps2', 'portable.ini'), '');
  const mcd = put(S('ps2', 'memcards', 'Mcd001.ps2'));
  assert.deepEqual(sf.findSave(ps2, put(S('roms', 'GT4.iso'))), { path: mcd, file: true, exact: false, reason: 'shared' });
  const duck = emu('duck', 'duckstation-qt-x64-ReleaseLTCG.exe');
  put(S('duck', 'portable.txt'), ''); put(S('duck', 'settings.ini'), '[Main]\n');
  const card = put(S('duck', 'memcards', 'Crash Bandicoot_1.mcd'));
  put(S('duck', 'memcards', 'shared_card_1.mcd'));
  assert.deepEqual(sf.findSave(duck, put(S('roms', 'Crash Bandicoot (Europe).cue'))), { path: card, file: true, exact: true });
  assert.deepEqual(sf.findSave(duck, put(S('roms', 'Spyro (Europe).cue'))).path, S('duck', 'memcards'));

  // PPSSPP (portable) : SAVEDATA/<identifiant>…, identifiant lu dans UMD_DATA.BIN de l'ISO
  const iso = Buffer.alloc(2048 * 24);
  iso.write('\x01CD001', 16 * 2048, 'latin1');
  iso[16 * 2048 + 156] = 34; iso.writeUInt32LE(20, 16 * 2048 + 158); iso.writeUInt32LE(2048, 16 * 2048 + 166);
  const nm = Buffer.from('UMD_DATA.BIN;1', 'latin1');
  iso[20 * 2048] = 33 + nm.length; iso.writeUInt32LE(21, 20 * 2048 + 2); iso.writeUInt32LE(64, 20 * 2048 + 10); iso[20 * 2048 + 32] = nm.length; nm.copy(iso, 20 * 2048 + 33);
  iso.write('ULUS-10041|0000000000000001|0001|G', 21 * 2048, 'latin1');
  const ppsspp = emu('ppsspp', 'PPSSPPWindows64.exe');
  const pspSave = S('ppsspp', 'memstick', 'PSP', 'SAVEDATA', 'ULUS10041DATA00');
  fs.mkdirSync(pspSave, { recursive: true });
  assert.deepEqual(sf.findSave(ppsspp, put(S('roms', 'Crisis Core.iso'), iso)), { path: pspSave, file: false, exact: true });

  for (const [k, v] of Object.entries(env)) if (v === undefined) delete process.env[k]; else process.env[k] = v;
}

// --- Vrai lancement avec cmd.exe comme "émulateur" ---
(async () => {
  // Faux émulateur = node + petit script qui écrit l'argument reçu dans un fichier
  const out = path.join(tmp, 'lance.txt');
  const script = path.join(tmp, 'faux emu.js');
  fs.writeFileSync(script, `require('fs').writeFileSync(${JSON.stringify(out)}, process.argv[2]);`);
  const fake = { name: 'Faux émulateur', exe: process.execPath, args: `"${script}" "{rom}"` };
  await launch(fake, rom);
  for (let i = 0; i < 50 && !fs.existsSync(out); i++) await new Promise((r) => setTimeout(r, 100));
  assert.equal(fs.readFileSync(out, 'utf8'), rom, "l'émulateur reçoit le chemin exact de la ROM");

  await assert.rejects(launch(fake, path.join(tmp, 'absente.sfc')), /ROM introuvable/);
  await assert.rejects(launch({ ...fake, exe: 'C:\\nope\\x.exe' }, rom), /Émulateur introuvable/);

  await Promise.all(later);
  fs.rmSync(tmp, { recursive: true, force: true });
  console.log('\n✓ Tous les tests passent');
})().catch((e) => { console.error(e); process.exit(1); });

// Test rapide sans Electron : faux dossier de ROMs + faux émulateurs.
// Lancer avec : npm test
const fs = require('fs');
const os = require('os');
const path = require('path');
const assert = require('assert');
const { scanLibrary } = require('../lib/scanner');
const { detectEmulators, buildCommand, launch } = require('../lib/emulators');

const tmp = fs.mkdtempSync(path.join(os.tmpdir(), 'launcher-test-'));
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

  fs.rmSync(tmp, { recursive: true, force: true });
  console.log('\n✓ Tous les tests passent');
})().catch((e) => { console.error(e); process.exit(1); });

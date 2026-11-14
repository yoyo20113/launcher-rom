// Test sans émulateur : « Utiliser dans l'émulateur » écrit les bons fichiers de triches (melonDS, RetroArch).
const fs = require('fs');
const os = require('os');
const path = require('path');
const assert = require('assert');
const ci = require('../lib/cheatinstall');

const tmp = fs.mkdtempSync(path.join(os.tmpdir(), 'launcher-cheats-'));
const write = (p, text) => { const f = path.join(tmp, p); fs.mkdirSync(path.dirname(f), { recursive: true }); fs.writeFileSync(f, text); return f; };
const read = (p) => fs.readFileSync(path.join(tmp, p), 'utf8');
process.env.APPDATA = path.join(tmp, 'AppData'); // aucune config « globale » de l'utilisateur
process.env.LOCALAPPDATA = path.join(tmp, 'Local');

const money = { desc: 'Max Money', code: '94000130+FFFB0000+B2101D40+00000000' };
const walls = { desc: 'Walk Through Walls', code: '1205DAA2+00000200' };

// ---------- melonDS ----------
const melon = { name: 'melonDS', exe: write('melonds/melonDS.exe', ''), args: '"{rom}"' };
const rom = write('roms/Pokémon Version Noire - ROM Hélio.nds', '');
assert.ok(ci.supports(melon));

let r = ci.useCheat(melon, rom, money, true);
assert.deepEqual(r.active, [ci.normCode(money.code)]);
assert.equal(r.file, path.join(tmp, 'roms', 'Pokémon Version Noire - ROM Hélio.mch'), '.mch à côté de la ROM');
assert.equal(read('roms/Pokémon Version Noire - ROM Hélio.mch'),
  'CAT Launcher ROM\r\n\r\nCODE 1 Max Money\r\n94000130 FFFB0000\r\nB2101D40 00000000\r\n\r\n');
assert.match(read('melonds/melonDS.toml'), /^EnableCheats = true$[\s\S]*\[Instance0\]\r?\nEnableCheats = true/m, 'triches activées (jamais lancé : config à côté de l’exe)');

ci.useCheat(melon, rom, walls, true);
assert.equal(ci.activeCheats(melon, rom).length, 2, 'plusieurs codes à la fois');
ci.useCheat(melon, rom, money, true);
assert.equal(ci.parseMch(read('roms/Pokémon Version Noire - ROM Hélio.mch'))[0].codes.length, 2, 'pas de doublon');

r = ci.useCheat(melon, rom, money, false);
assert.deepEqual(r.active, [ci.normCode(walls.code)], 'retiré');

// Codes ajoutés à la main dans melonDS : gardés ; retirer un des leurs le désactive seulement
const rom2 = write('roms/Autre.nds', '');
write('roms/Autre.mch', 'CAT Mes codes\r\n\r\nCODE 1 Infinite HP\r\n12345678 00000063\r\n\r\n');
ci.useCheat(melon, rom2, money, true);
let cats = ci.parseMch(read('roms/Autre.mch'));
assert.deepEqual(cats.map((c) => [c.name, c.codes.length]), [['Mes codes', 1], ['Launcher ROM', 1]]);
ci.useCheat(melon, rom2, { desc: 'Infinite HP', code: '12345678+00000063' }, false);
cats = ci.parseMch(read('roms/Autre.mch'));
assert.equal(cats[0].codes[0].enabled, false, 'code de l’utilisateur désactivé, pas supprimé');

// Config existante : réglages gardés, EnableCheats remplacé
fs.writeFileSync(melon.exe.replace('melonDS.exe', 'melonDS.toml'), 'SaveFilePath = ""\n\n[Instance0]\nEnableCheats = false\nAudio = 1\n\n[Instance0.Keyboard]\nA = 65\n');
ci.useCheat(melon, rom, money, true);
const toml = read('melonds/melonDS.toml');
assert.match(toml, /\[Instance0\]\nEnableCheats = true\nAudio = 1/);
assert.match(toml, /\[Instance0\.Keyboard\]\nA = 65/);
assert.equal(toml.match(/EnableCheats/g).length, 2);

// Dossier de triches choisi dans melonDS
fs.writeFileSync(melon.exe.replace('melonDS.exe', 'melonDS.toml'), `[Instance0]\nCheatFilePath = "${path.join(tmp, 'mch').replace(/\\/g, '\\\\')}"\n`);
assert.equal(ci.useCheat(melon, rom, money, true).file, path.join(tmp, 'mch', 'Pokémon Version Noire - ROM Hélio.mch'), 'CheatFilePath (chaîne toml échappée)');

// Code qui n'est pas de l'Action Replay DS
assert.throws(() => ci.useCheat(melon, rom, { desc: 'Game Genie', code: 'SXIOPO' }, true), /format/);

// Un seul code à la fois : l'ancien est supprimé avant d'ajouter le nouveau
const rom3 = write('roms/Unique.nds', '');
ci.WRITERS.melonDS.single = true;
ci.useCheat(melon, rom3, money, true);
r = ci.useCheat(melon, rom3, walls, true);
assert.deepEqual(r.active, [ci.normCode(walls.code)]);
assert.equal(ci.parseMch(fs.readFileSync(r.file, 'utf8'))[0].codes.length, 1, 'l’ancien code est supprimé');
ci.WRITERS.melonDS.single = false;

// ---------- RetroArch ----------
const ra = write('RetroArch/retroarch.exe', '');
write('RetroArch/info/mgba_libretro.info', 'display_name = "Nintendo - Game Boy Advance (mGBA)"\ncorename = "mGBA"\n');
write('RetroArch/retroarch.cfg', 'apply_cheats_after_load = "false"\ncheat_database_path = ":\\cheats"\nvideo_fullscreen = "true"\n');
const rae = { name: 'RetroArch (mgba)', exe: ra, args: '-L "{emudir}\\cores\\mgba_libretro.dll" -f "{rom}"' };
const gba = write('roms/Pokemon - Emerald Version (USA, Europe).gba', '');
assert.ok(ci.supports(rae));
assert.ok(!ci.supports({ name: 'RetroArch', exe: ra, args: '"{rom}"' }), 'sans cœur : on ne sait pas où ranger');

const gs = { desc: 'Infinite Money', code: '82025838+0000', extra: { handler: '0', address: '0' } };
r = ci.useCheat(rae, gba, gs, true);
assert.equal(r.file, path.join(tmp, 'RetroArch', 'cheats', 'mGBA', 'Pokemon - Emerald Version (USA, Europe).cht'));
const entries = ci.parseChtEntries(fs.readFileSync(r.file, 'utf8'));
assert.deepEqual(entries, [{ handler: '0', address: '0', desc: 'Infinite Money', code: '82025838+0000', enable: 'true' }]);
assert.match(read('RetroArch/retroarch.cfg'), /^apply_cheats_after_load = "true"$/m, 'appliquées au lancement');
assert.match(read('RetroArch/retroarch.cfg'), /^video_fullscreen = "true"$/m);
ci.useCheat(rae, gba, { desc: 'Max Items', code: '82005274+0063' }, true);
assert.equal(ci.activeCheats(rae, gba).length, 2);
assert.deepEqual(ci.useCheat(rae, gba, gs, false).active, [ci.normCode('82005274+0063')]);

// Émulateur sans écriture automatique
assert.ok(!ci.supports({ name: 'DuckStation', exe: 'C:/x/duckstation-qt-x64-ReleaseLTCG.exe' }));
assert.throws(() => ci.useCheat({ name: 'DuckStation', exe: 'C:/x/duckstation-qt-x64-ReleaseLTCG.exe' }, 'x.cue', money, true), /pas encore/);

fs.rmSync(tmp, { recursive: true, force: true });
console.log('✓ Triches dans l’émulateur : tout passe');

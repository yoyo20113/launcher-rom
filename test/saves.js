// Test sans émulateur : faux dossiers de ROMs et d'émulateurs, export en zip puis import.
const fs = require('fs');
const os = require('os');
const path = require('path');
const assert = require('assert');
const { execFileSync } = require('child_process');
const saves = require('../lib/saves');

const tmp = fs.mkdtempSync(path.join(os.tmpdir(), 'launcher-saves-'));
const P = (...a) => path.join(tmp, ...a);
const put = (file, data) => { fs.mkdirSync(path.dirname(file), { recursive: true }); fs.writeFileSync(file, data); return file; };

// --- Jeux ---
const gba = put(P('roms', 'gba', 'Zelda - Minish Cap (Europe).gba'), 'rom');
const snes = put(P('roms', 'snes', 'Super Mario World (USA).sfc'), 'rom');
const wii = put(P('roms', 'wii', 'Super Smash.iso'), Buffer.concat([Buffer.from('RSBE01'), Buffer.alloc(100)]));
const nds = put(P('roms', 'nds', 'Zelda - Minish Cap (Europe).nds'), 'rom'); // même nom, autre console

// ISO PSP minimale : volume descriptor, dossier racine, UMD_DATA.BIN
const iso = Buffer.alloc(2048 * 24);
iso.write('\x01CD001', 16 * 2048, 'latin1');
const rootRec = Buffer.alloc(34); rootRec.writeUInt32LE(20, 2); rootRec.writeUInt32LE(2048, 10); rootRec[0] = 34;
rootRec.copy(iso, 16 * 2048 + 156);
const nameBuf = Buffer.from('UMD_DATA.BIN;1', 'latin1');
const rec = Buffer.alloc(33 + nameBuf.length); rec[0] = rec.length; rec.writeUInt32LE(21, 2); rec.writeUInt32LE(64, 10); rec[32] = nameBuf.length; nameBuf.copy(rec, 33);
rec.copy(iso, 20 * 2048);
iso.write('ULUS10041|0000000000000000|0000|G', 21 * 2048, 'latin1');
const psp = put(P('roms', 'psp', 'Persona.iso'), iso);

const ncsd = Buffer.alloc(0x200); ncsd.write('NCSD', 0x100, 'latin1');
Buffer.from('0004000000123400', 'hex').reverse().copy(ncsd, 0x108);
const ds3 = put(P('roms', '3ds', 'Zelda 3D.3ds'), ncsd);

const wiiuRpx = put(P('roms', 'wiiu', 'Mario Kart', 'code', 'game.rpx'), 'x');
put(P('roms', 'wiiu', 'Mario Kart', 'meta', 'meta.xml'), '<menu><title_id type="hexBinary" length="8">00050000101C9500</title_id></menu>');
put(P('roms', 'ps1', 'Crash.cue'), 'cue');

const g = (file, system, name) => ({ path: file, file: path.basename(file), base: path.basename(file, path.extname(file)), name, system });
const games = [
  g(gba, 'gba', 'The Legend of Zelda - Minish Cap'), g(nds, 'nds', 'The Legend of Zelda - Minish Cap'),
  g(snes, 'snes', 'Super Mario World'), g(wii, 'wii', 'Super Smash'), g(psp, 'psp', 'Persona'),
  g(ds3, '3ds', 'Zelda 3D'), g(wiiuRpx, 'wiiu', 'Mario Kart'), g(P('roms', 'ps1', 'Crash.cue'), 'ps1', 'Crash'),
];

// --- Émulateurs ---
const exe = (...a) => put(P('emus', ...a), 'exe');
const emulators = [
  { id: 'ra', name: 'RetroArch (snes9x)', exe: exe('ra', 'retroarch.exe'), systems: ['snes'] },
  { id: 'mgba', name: 'mGBA', exe: exe('mgba', 'mGBA.exe'), systems: ['gba'] },
  { id: 'dol', name: 'Dolphin', exe: exe('dol', 'Dolphin.exe'), systems: ['wii'] },
  { id: 'ppsspp', name: 'PPSSPP', exe: exe('pp', 'PPSSPPWindows64.exe'), systems: ['psp'] },
  { id: 'azahar', name: 'Azahar', exe: exe('az', 'azahar.exe'), systems: ['3ds'] },
  { id: 'cemu', name: 'Cemu', exe: exe('cemu', 'Cemu.exe'), systems: ['wiiu'] },
  { id: 'duck', name: 'DuckStation', exe: exe('duck', 'duckstation-qt-x64-ReleaseLTCG.exe'), systems: ['ps1'] },
  { id: 'melon', name: 'melonDS', exe: exe('melon', 'melonDS.exe'), systems: ['nds'] },
];
const ctx = { games, emulators, defaults: {} };

// --- Sauvegardes ---
const files = {
  [P('roms', 'gba', 'Zelda - Minish Cap (Europe).sav')]: 'zelda-gba',
  [P('roms', 'nds', 'Zelda - Minish Cap (Europe).sav')]: 'zelda-nds',
  [P('emus', 'ra', 'saves', 'Super Mario World (USA).srm')]: 'smw',
  [P('emus', 'ra', 'states', 'Super Mario World (USA).state1')]: 'smw-state',
  [P('emus', 'dol', 'User', 'Wii', 'title', '00010000', '52534245', 'data', 'save.bin')]: 'wii',
  [P('emus', 'pp', 'memstick', 'PSP', 'SAVEDATA', 'ULUS10041DATA00', 'DATA.BIN')]: 'psp',
  [P('emus', 'pp', 'memstick', 'PSP', 'SAVEDATA', 'ULUS99999DATA00', 'DATA.BIN')]: 'autre jeu',
  [P('emus', 'az', 'user', 'sdmc', 'Nintendo 3DS', 'a'.repeat(32), 'b'.repeat(32), 'title', '00040000', '00123400', 'data', '00000001.sav')]: '3ds',
  [P('emus', 'cemu', 'portable', 'mlc01', 'usr', 'save', '00050000', '101c9500', 'user', '80000001', 'game.sav')]: 'wiiu',
  [P('emus', 'duck', 'memcards', 'shared_card_1.mcd')]: 'card',
};
fs.mkdirSync(P('emus', 'dol', 'User'), { recursive: true });
fs.mkdirSync(P('emus', 'pp', 'memstick'), { recursive: true });
fs.mkdirSync(P('emus', 'az', 'user'), { recursive: true });
fs.mkdirSync(P('emus', 'cemu', 'portable'), { recursive: true });
for (const [f, c] of Object.entries(files)) put(f, c);

// --- Identifiants lus dans les ROMs ---
assert.equal(saves.wiiGameId(wii), 'RSBE01');
assert.equal(saves.pspGameId(psp), 'ULUS10041');
assert.equal(saves.threeDsTitleId(ds3), '0004000000123400');
assert.equal(saves.wiiuTitleId(wiiuRpx), '00050000101c9500');

// --- Export ---
const found = saves.collectSaves(ctx);
const names = found.items.map((i) => i.name).sort();
assert.deepEqual(names, [
  'Saves/Nintendo 3DS/Zelda 3D/data/00000001.sav',
  'Saves/Game Boy Advance/The Legend of Zelda - Minish Cap/Zelda - Minish Cap (Europe).sav',
  'Saves/Nintendo DS/The Legend of Zelda - Minish Cap/Zelda - Minish Cap (Europe).sav',
  'Saves/PSP/Persona/ULUS10041DATA00/DATA.BIN',
  'Saves/PlayStation/(Cartes mémoire)/shared_card_1.mcd',
  'Saves/Super Nintendo/Super Mario World/Super Mario World (USA).srm',
  'Saves/Super Nintendo/Super Mario World/Super Mario World (USA).state1',
  'Saves/Wii U/Mario Kart/user/80000001/game.sav',
  'Saves/Wii/Super Smash/data/save.bin',
].sort());
assert.equal(found.games, 7);

const zipPath = P('out', 'export.zip');
fs.mkdirSync(P('out'));
saves.writeExport(found.items, zipPath);
assert.ok(!fs.existsSync(`${zipPath}.part`));

// Le zip est un vrai zip : 7-Zip le relit et le teste
const sevenZip = require('7zip-bin').path7za;
const test = execFileSync(sevenZip, ['t', zipPath], { encoding: 'utf8' });
assert.ok(/Everything is Ok/.test(test), test);

// --- Import après avoir perdu les sauvegardes ---
const backup = Object.fromEntries(Object.keys(files).map((f) => [f, fs.readFileSync(f, 'utf8')]));
for (const f of Object.keys(files)) fs.rmSync(f);
const r = saves.importSaves([zipPath], ctx);
assert.deepEqual(r.skipped, []);
assert.equal(r.placed, 9);
for (const [f, c] of Object.entries(backup)) {
  if (f.includes('ULUS99999')) assert.ok(!fs.existsSync(f), "la sauvegarde d'un autre jeu n'est pas exportée");
  else assert.equal(fs.readFileSync(f, 'utf8'), c, f);
}

// Rejouer l'import : rien de changé
const again = saves.importSaves([zipPath], ctx);
assert.equal(again.same, 9);
assert.equal(again.placed + again.replaced, 0);

// Une sauvegarde différente est remplacée, l'ancienne gardée
const smw = P('emus', 'ra', 'saves', 'Super Mario World (USA).srm');
fs.writeFileSync(smw, 'autre');
const rep = saves.importSaves([zipPath], ctx);
assert.equal(rep.replaced, 1);
assert.equal(fs.readFileSync(smw, 'utf8'), 'smw');
assert.ok(fs.readdirSync(path.dirname(smw)).some((f) => f.endsWith('.bak-launcher')));

// --- Sauvegardes seules ---
const loose = put(P('in', 'Super Mario World (USA).srm'), 'loose');
const lr = saves.importSaves([loose], ctx);
assert.equal(lr.replaced, 1);
assert.equal(fs.readFileSync(smw, 'utf8'), 'loose');
// Le nom suffit : c'est le jeu de la bibliothèque (nom propre ou nom de ROM) qui reçoit le fichier, avec le nom de sa ROM
const byName = put(P('in', 'Super Mario World.sav'), 'by-name');
saves.importSaves([byName], ctx);
assert.equal(fs.readFileSync(P('emus', 'ra', 'saves', 'Super Mario World (USA).sav'), 'utf8'), 'by-name');
// Nom partagé par deux consoles : on ne devine pas
const amb = saves.importSaves([put(P('in', 'Zelda - Minish Cap (Europe).sav'), 'x')], ctx);
assert.equal(amb.skipped.length, 1);
assert.match(amb.skipped[0].reason, /plusieurs jeux/);
const unknown = saves.importSaves([put(P('in', 'Inconnu.srm'), 'x'), put(P('in', 'note.txt'), 'x')], ctx);
assert.equal(unknown.skipped.length, 2);

// --- Zip piégé : rien ne sort du dossier ---
const evil = put(P('in', 'evil.txt'), 'evil');
const evilZip = P('in', 'evil.zip');
saves.writeZip(evilZip, [
  { name: 'Saves/Wii/Super Smash/../../../../evil.txt', abs: evil },
  { name: 'Saves/Wii/Super Smash/data/../../x.bin', abs: evil },
  { name: '../../evil.srm', abs: evil },
]);
const er = saves.importSaves([evilZip], ctx);
assert.equal(er.placed + er.replaced, 0);
assert.equal(er.skipped.length, 3);
assert.ok(!fs.existsSync(P('evil.txt')) && !fs.existsSync(path.join(tmp, '..', 'evil.txt')));

// --- Zip fait par un autre outil (7-Zip) ---
const other = P('in', 'other');
put(path.join(other, 'Saves', 'Game Boy Advance', 'The Legend of Zelda - Minish Cap', 'Zelda.srm'), 'via-7z');
const sevenZip2 = P('in', 'seven.zip');
execFileSync(sevenZip, ['a', '-tzip', sevenZip2, 'Saves'], { cwd: other });
const sr = saves.importSaves([sevenZip2], ctx);
assert.deepEqual(sr.skipped, []);
assert.equal(fs.readFileSync(P('roms', 'gba', 'Zelda - Minish Cap (Europe).sav'), 'utf8'), 'zelda-gba', 'renommée d\'après la ROM : .srm -> .srm à côté de la ROM');

console.log('saves : OK');
fs.rmSync(tmp, { recursive: true, force: true });

// Tests de la logique sans interface : reconnaissance des jeux et Intents envoyés aux émulateurs.
//   npm test  (dans mobile/)
const assert = require('assert');
const { buildLibrary, detectSystem } = require('../www/js/library');
const EMU = require('../www/js/emulators');

let n = 0;
const test = (name, fn) => {
  fn();
  n++;
  console.log(`ok  ${name}`);
};

const file = (dirs, name, folder = 'content://x/tree/primary%3AROMs') => ({
  uri: `${folder}/document/${encodeURIComponent(`primary:${dirs.join('/')}/${name}`)}`,
  id: `primary:${dirs.join('/')}/${name}`,
  name, size: 1024, modified: 0, dirs, folder,
});

test('console par extension unique', () => {
  assert.strictEqual(detectSystem('Super Mario World (USA).sfc', ['ROMs']), 'snes');
  assert.strictEqual(detectSystem('Jeu [0100ABCD12345000][v0].nsp', ['Téléchargements']), 'switch');
});

test('format partagé : console d\'après le dossier', () => {
  assert.strictEqual(detectSystem('jeu.iso', ['ROMs', 'PS2']), 'ps2');
  assert.strictEqual(detectSystem('jeu.iso', ['ROMs', 'GameCube']), 'gamecube');
  assert.strictEqual(detectSystem('jeu.iso', ['ROMs']), null);
});

test('console imposée au dossier', () => {
  assert.strictEqual(detectSystem('jeu.iso', ['ROMs'], 'psp'), 'psp');
  assert.strictEqual(detectSystem('jeu.sfc', ['ROMs'], 'psp'), null);
});

test('bibliothèque : pistes, jaquettes locales, noms', () => {
  const files = [
    file(['ROMs', 'PS1'], 'Crash Bandicoot (USA).cue'),
    file(['ROMs', 'PS1'], 'Crash Bandicoot (USA) (Track 1).bin'),
    file(['ROMs', 'SNES'], 'Legend of Zelda, The - A Link to the Past (USA).sfc'),
    file(['ROMs', 'SNES', 'covers'], 'Legend of Zelda, The - A Link to the Past (USA).png'),
    file(['ROMs', 'SNES'], 'Super Mario World (USA).sfc'),
    file(['ROMs', 'SNES'], 'Super Mario World (Europe).sfc'),
    file(['ROMs'], 'notes.txt'),
    file(['ROMs'], 'bizarre.xyz'),
  ];
  const { games, unknown } = buildLibrary(files);
  const names = games.map((g) => g.name);
  assert.deepStrictEqual(names, ['Crash Bandicoot', 'Super Mario World (Europe)', 'Super Mario World (USA)', 'The Legend of Zelda - A Link to the Past']);
  assert.strictEqual(unknown, 1);
  const zelda = games.find((g) => g.system === 'snes' && g.name.includes('Zelda'));
  assert.ok(zelda.localCover && zelda.localCover.endsWith('.png'));
});

test('Wii U décompressé : nom du dossier du jeu', () => {
  const { games } = buildLibrary([file(['ROMs', 'Wii U', 'Mario Kart 8', 'code'], 'Turbo.rpx')]);
  assert.strictEqual(games[0].name, 'Mario Kart 8');
});

test('chemin de fichier depuis un document id', () => {
  assert.strictEqual(EMU.docPath('primary:ROMs/SNES/a.sfc'), '/storage/emulated/0/ROMs/SNES/a.sfc');
  assert.strictEqual(EMU.docPath('1A2B-3C4D:ROMs/a.iso'), '/storage/1A2B-3C4D/ROMs/a.iso');
  assert.strictEqual(EMU.docPath('raw:/storage/emulated/0/Download/a.gba'), '/storage/emulated/0/Download/a.gba');
  assert.strictEqual(EMU.docPath('msf:1234'), null);
});

const settings = { systemEmu: {}, gameEmu: {}, cores: {}, customEmus: [] };
const game = { id: 'g1', uri: 'content://x/document/primary%3AROMs%2Fa.sfc', docId: 'primary:ROMs/SNES/a.sfc', system: 'snes', name: 'A' };

test('choix de l\'émulateur : installé et préféré, sinon « Ouvrir avec… »', () => {
  assert.strictEqual(EMU.resolveProfile({ system: 'snes' }, settings, new Set()).id, 'generic');
  assert.strictEqual(EMU.resolveProfile({ system: 'snes' }, settings, new Set(['com.retroarch'])).id, 'retroarch');
  assert.strictEqual(EMU.resolveProfile({ system: 'ps1' }, settings, new Set(['com.retroarch', 'com.github.stenzek.duckstation'])).id, 'duckstation');
  const s2 = { ...settings, systemEmu: { ps1: 'retroarch' }, gameEmu: { g9: 'generic' } };
  assert.strictEqual(EMU.resolveProfile({ system: 'ps1' }, s2, new Set()).id, 'retroarch');
  assert.strictEqual(EMU.resolveProfile({ system: 'ps1', gameId: 'g9' }, s2, new Set()).id, 'generic');
});

test('Intent RetroArch : chemin de fichier et cœur', () => {
  const installed = new Set(['com.retroarch.aarch64']);
  const intent = EMU.buildIntent(EMU.byId.retroarch, game, { installed, settings });
  assert.strictEqual(intent.component, 'com.retroarch.aarch64/com.retroarch.browser.retroactivity.RetroActivityFuture');
  assert.strictEqual(intent.extras.ROM, '/storage/emulated/0/ROMs/SNES/a.sfc');
  assert.strictEqual(intent.extras.LIBRETRO, '/data/data/com.retroarch.aarch64/cores/snes9x_libretro_android.so');
  assert.ok(intent.clearTask);
});

test('Intent RetroArch impossible sans chemin de fichier', () => {
  assert.throws(() => EMU.buildIntent(EMU.byId.retroarch, { ...game, docId: 'msf:12' }, { installed: new Set(['com.retroarch']), settings }), /chemin/);
});

test('Intent par URI (Dolphin, « Ouvrir avec… »)', () => {
  const g = { ...game, system: 'gamecube' };
  const d = EMU.buildIntent(EMU.byId.dolphin, g, { installed: new Set(['org.dolphinemu.dolphinemu']), settings });
  assert.strictEqual(d.component, 'org.dolphinemu.dolphinemu/.ui.main.MainActivity');
  assert.strictEqual(d.extras.AutoStartFile, game.uri);
  const any = EMU.buildIntent(EMU.GENERIC, g, { installed: new Set(), settings });
  assert.deepStrictEqual([any.action, any.data, any.chooser], ['android.intent.action.VIEW', game.uri, true]);
});

test('émulateur personnalisé', () => {
  const p = EMU.customProfile({ id: 'c1', name: 'X', pkg: 'org.x.emu', activity: '.Main', mode: 'extra', extraKey: 'rom', value: 'path', systems: ['snes'] });
  const i = EMU.buildIntent(p, game, { installed: new Set(['org.x.emu']), settings });
  assert.strictEqual(i.component, 'org.x.emu/.Main');
  assert.strictEqual(i.extras.rom, '/storage/emulated/0/ROMs/SNES/a.sfc');
  assert.strictEqual(EMU.resolveProfile({ system: 'snes' }, { ...settings, customEmus: [p] }, new Set(['org.x.emu'])).id, 'c1');
});

console.log(`\n${n} tests réussis`);

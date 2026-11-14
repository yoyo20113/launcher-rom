// Test des mods : patchs IPS / BPS / UPS construits à la main, puis gestion par jeu (ROM d'origine intacte).
const fs = require('fs');
const os = require('os');
const path = require('path');
const assert = require('assert');
const { createMods, applyPatch, patchKind, crc32 } = require('../lib/mods');
const { createStore, memoryAdapter } = require('../lib/store');

const rom = Buffer.from('ABCDEFGHIJKLMNOP', 'latin1');
const target = Buffer.from('ABxyEFGHIJKLzzzzQR', 'latin1'); // 2 octets changés, 4 répétés, 2 ajoutés

// --- IPS : un bloc normal, un bloc répété, EOF
const be = (n, len) => { const b = Buffer.alloc(len); b.writeUIntBE(n, 0, len); return b; };
const ips = Buffer.concat([
  Buffer.from('PATCH'),
  be(2, 3), be(2, 2), Buffer.from('xy'),
  be(12, 3), be(0, 2), be(4, 2), Buffer.from('z'),
  be(16, 3), be(2, 2), Buffer.from('QR'),
  Buffer.from('EOF'),
]);
assert.strictEqual(patchKind(ips), 'ips');
assert.deepStrictEqual(applyPatch(rom, ips), target);
assert.deepStrictEqual(rom, Buffer.from('ABCDEFGHIJKLMNOP', 'latin1'), 'la ROM donnée ne bouge pas');

// --- UPS : XOR des octets qui changent
const vint = (n) => { const out = []; for (;;) { const x = n & 0x7f; n >>= 7; if (n === 0) { out.push(0x80 | x); break; } out.push(x); n--; } return Buffer.from(out); };
const u32 = (n) => { const b = Buffer.alloc(4); b.writeUInt32LE(n >>> 0); return b; };
const padded = Buffer.concat([rom, Buffer.alloc(target.length - rom.length)]);
const hunks = [];
let last = 0;
for (let i = 0; i < target.length;) {
  if (padded[i] === target[i]) { i++; continue; }
  let j = i;
  const run = [];
  while (j < target.length && padded[j] !== target[j]) run.push(padded[j] ^ target[j++]);
  hunks.push(vint(i - last), Buffer.from(run), Buffer.from([0]));
  last = j + 1; // la série + l'octet 0 de fin
  i = j;
}
const upsBody = Buffer.concat([Buffer.from('UPS1'), vint(rom.length), vint(target.length), ...hunks, u32(crc32(rom)), u32(crc32(target))]);
const ups = Buffer.concat([upsBody, u32(crc32(upsBody))]);
assert.strictEqual(patchKind(ups), 'ups');
assert.deepStrictEqual(applyPatch(rom, ups), target);

// --- BPS
const act = (cmd, len) => vint(((len - 1) * 4) + cmd);
// Tout en TargetRead (valide aussi)
const simple = Buffer.concat([Buffer.from('BPS1'), vint(rom.length), vint(target.length), vint(0), act(1, target.length), target]);
const bps = Buffer.concat([simple, u32(crc32(rom)), u32(crc32(target))]);
const bpsFull = Buffer.concat([bps, u32(crc32(bps))]);
assert.strictEqual(patchKind(bpsFull), 'bps');
assert.deepStrictEqual(applyPatch(rom, bpsFull), target);

// BPS avec SourceRead + TargetRead + TargetCopy (recopie « xyz » depuis l'offset 2)
const t2 = Buffer.from('ABxyzxyz', 'latin1');
const body2 = Buffer.concat([
  Buffer.from('BPS1'), vint(rom.length), vint(t2.length), vint(0),
  act(0, 2), act(1, 3), Buffer.from('xyz'), act(3, 3), vint(2 << 1), // TargetCopy : 3 octets depuis l'offset 2 de la cible
  u32(crc32(rom)), u32(crc32(t2)),
]);
const bps2 = Buffer.concat([body2, u32(crc32(body2))]);
const got2 = applyPatch(rom, bps2);
assert.strictEqual(got2.toString('latin1'), 'ABxyzxyz');

// Mauvaise ROM : message clair, pas de ROM abîmée
assert.throws(() => applyPatch(Buffer.from('AAAAAAAAAAAAAAAA'), bpsFull), /pas fait pour cette ROM/);
assert.throws(() => applyPatch(rom, Buffer.from('n importe quoi')), /non pris en charge/);
const broken = Buffer.from(ups); broken[8] ^= 1;
assert.throws(() => applyPatch(rom, broken), /abîmé/);

// --- Gestion par jeu
const tmp = fs.mkdtempSync(path.join(os.tmpdir(), 'launcher-mods-'));
const store = createStore(memoryAdapter({}));
const mods = createMods({ store, dir: path.join(tmp, 'mods') });
const game = path.join(tmp, 'Jeu (Europe).gba');
fs.writeFileSync(game, rom);
const ipsFile = path.join(tmp, 'Super Hack v1.ips');
fs.writeFileSync(ipsFile, ips);

assert.strictEqual(mods.resolve(game), game, 'sans mod : la ROM telle quelle');
assert.throws(() => mods.add(game, game), /n'est pas un patch/);

let list = mods.add(game, ipsFile);
assert.deepStrictEqual(list.map((m) => [m.name, m.kind, m.enabled]), [['Super Hack v1', 'ips', true]]);
fs.rmSync(ipsFile); // le patch a été copié : le fichier d'origine peut disparaître

const modded = mods.resolve(game);
assert.notStrictEqual(modded, game);
assert.strictEqual(path.basename(modded), 'Jeu (Europe).gba', 'même nom que la ROM : les sauvegardes suivent');
assert.deepStrictEqual(fs.readFileSync(modded), target);
assert.deepStrictEqual(fs.readFileSync(game), rom, 'la ROM d\'origine est intacte');
assert.strictEqual(mods.resolve(game), modded, 'copie réutilisée tant que rien ne change');

// Désactivé : retour à la ROM d'origine
list = mods.setEnabled(game, list[0].id, false);
assert.strictEqual(mods.resolve(game), game);
list = mods.setEnabled(game, list[0].id, true);
assert.strictEqual(mods.resolve(game), modded);

// ROM compressée : refus clair
const zip = path.join(tmp, 'Autre.zip');
fs.writeFileSync(zip, 'zip');
fs.writeFileSync(path.join(tmp, 'p.ips'), ips);
mods.add(zip, path.join(tmp, 'p.ips'));
assert.throws(() => mods.resolve(zip), /compressée/);

// Suppression : plus de mod, et le patch copié disparaît
const copied = fs.readdirSync(path.join(tmp, 'mods', 'patches')).length;
list = mods.remove(game, list[0].id);
assert.deepStrictEqual(list, []);
assert.strictEqual(fs.readdirSync(path.join(tmp, 'mods', 'patches')).length, copied - 1);
assert.strictEqual(mods.resolve(game), game);

// --- Mods en dossier : copiés chez l'émulateur, retirés à l'identique
const modFolders = require('../lib/modfolders');
const put = (f, d = 'x') => { fs.mkdirSync(path.dirname(f), { recursive: true }); fs.writeFileSync(f, d); return f; };
const modSrc = path.join(tmp, 'Mod Texture');
put(path.join(modSrc, 'Pack v2', 'romfs', 'img', 'a.bin'), 'A');
put(path.join(modSrc, 'Pack v2', 'exefs', 'code.ips'), 'B');
assert.strictEqual(modFolders.findRoot(modSrc), path.join(modSrc, 'Pack v2'));
assert.strictEqual(modFolders.findRoot(path.join(tmp, 'mods')), null);

const folderCase = (exeName, emuName, portable, rom, expectDir) => {
  const emuDir = path.join(tmp, exeName);
  const exe = put(path.join(emuDir, exeName + '.exe'));
  fs.mkdirSync(path.join(emuDir, portable), { recursive: true });
  const emu = { name: emuName, exe, systems: [], args: '' };
  assert.ok(modFolders.supports(emu));
  const inst = modFolders.install(emu, rom, 'Mod Texture', path.join(modSrc, 'Pack v2'));
  assert.strictEqual(inst.files.length, 2);
  for (const f of inst.files) assert.ok(f.startsWith(path.join(emuDir, portable, ...expectDir)), f);
  assert.ok(inst.files.every((f) => fs.existsSync(f)));
  modFolders.uninstall(inst);
  assert.ok(!fs.existsSync(path.join(emuDir, portable, ...expectDir)), 'tout est retiré, dossier vide compris');
  assert.ok(fs.existsSync(path.join(emuDir, portable)), "mais pas le dossier de l'émulateur");
};
const ncsd = Buffer.alloc(0x200); ncsd.write('NCSD', 0x100, 'latin1');
Buffer.from('0004000000123400', 'hex').reverse().copy(ncsd, 0x108);
folderCase('azahar', 'Azahar / Citra', 'user', put(path.join(tmp, 'Zelda 3D.3ds'), ncsd), ['load', 'mods', '0004000000123400']);
folderCase('yuzu', 'Yuzu', 'user', put(path.join(tmp, 'Mario [0100152000022000][v0].nsp')), ['load', '0100152000022000', 'Mod Texture']);
folderCase('Ryujinx', 'Ryujinx', 'portable', path.join(tmp, 'Mario [0100152000022000][v0].nsp'), ['mods', 'contents', '0100152000022000', 'Mod Texture']);
assert.ok(!modFolders.supports({ exe: 'C:/mgba.exe' }));

// Dans la liste d'un jeu : ajouté (désactivé), installé, puis retiré avec ses fichiers
(async () => {
  const g3 = path.join(tmp, 'Zelda 3D.3ds');
  assert.strictEqual(await mods.addFolder(g3, modSrc), 'folder');
  let l = mods.list(g3);
  assert.deepStrictEqual(l.map((m) => [m.name, m.kind, m.enabled]), [['Mod Texture', 'folder', false]]);
  const m = mods.get(g3, l[0].id);
  const inst = modFolders.install({ name: 'Azahar / Citra', exe: path.join(tmp, 'azahar', 'azahar.exe') }, g3, m.name, m.file);
  l = mods.setInstalled(g3, m.id, inst);
  assert.deepStrictEqual([l[0].enabled, l[0].emulator], [true, 'Azahar / Citra']);
  assert.strictEqual(mods.resolve(g3), g3, 'un mod en dossier ne touche pas à la ROM');
  modFolders.uninstall(mods.get(g3, m.id).installed);
  mods.remove(g3, m.id);
  assert.deepStrictEqual(mods.list(g3), []);
  assert.ok(!fs.existsSync(m.file));
  put(path.join(tmp, 'Vide', 'notes.txt'));
  await assert.rejects(mods.addFolder(g3, path.join(tmp, 'Vide')), /ne ressemble pas à un mod/);

  fs.rmSync(tmp, { recursive: true, force: true });
  console.log('mods : OK');
})().catch((e) => { console.error(e); process.exit(1); });

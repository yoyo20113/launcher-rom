// Test du déchiffreur 3DS avec une fausse ROM NCSD fabriquée ici (clés factices, aucun vrai jeu).
// Lancer avec : node test/decrypt3ds.js
const fs = require('fs');
const os = require('os');
const path = require('path');
const crypto = require('crypto');
const assert = require('assert');
const { decryptRom, normalKey, baseIv, ivAt, freeOutputPath } = require('../lib/decrypt3ds');

const tmp = fs.mkdtempSync(path.join(os.tmpdir(), 'dec3ds-'));
const rnd = (n) => crypto.randomBytes(n);
const hex = (b) => b.toString('hex');
const keys = { generator: rnd(16), slots: { 0x2c: rnd(16), 0x25: rnd(16) } };
fs.writeFileSync(path.join(tmp, 'aes_keys.txt'),
  `generator=${hex(keys.generator)}\nslot0x2CKeyX=${hex(keys.slots[0x2c])}\nslot0x25KeyX=${hex(keys.slots[0x25])}\n`);

const enc = (key, iv, data) => crypto.createCipheriv('aes-128-ctr', key, iv).update(data);

function fakeNcch(method) {
  const hdr = Buffer.alloc(0x200);
  rnd(0x100).copy(hdr, 0);                       // « signature » = KeyY
  hdr.write('NCCH', 0x100, 'latin1');
  rnd(8).copy(hdr, 0x108);                        // ID de partition
  hdr.writeUInt32LE(0x800, 0x180);                // taille ExHeader
  hdr[0x188 + 3] = method;
  hdr[0x188 + 7] = 0;                             // chiffré
  hdr[0x188 + 6] = 0;                             // unité 0x200
  const exh = rnd(0x800);
  const code = rnd(0x400), icon = rnd(0x200);
  const exefs = Buffer.alloc(0x200 + 0x400 + 0x200);
  exefs.write('.code', 0, 'latin1'); exefs.writeUInt32LE(0, 8); exefs.writeUInt32LE(0x400, 12);
  exefs.write('icon', 16, 'latin1'); exefs.writeUInt32LE(0x400, 24); exefs.writeUInt32LE(0x200, 28);
  code.copy(exefs, 0x200); icon.copy(exefs, 0x600);
  const romfs = rnd(0x1000);
  const exeOff = (0x200 + 0x800) / 0x200;         // en unités
  hdr.writeUInt32LE(exeOff, 0x1a0); hdr.writeUInt32LE(exefs.length / 0x200, 0x1a4);
  const romOff = exeOff + exefs.length / 0x200;
  hdr.writeUInt32LE(romOff, 0x1b0); hdr.writeUInt32LE(romfs.length / 0x200, 0x1b4);
  const plain = Buffer.concat([hdr, exh, exefs, romfs]);

  // chiffrement (indépendant du code testé pour la découpe des régions)
  const pid = hdr.subarray(0x108, 0x110), y = hdr.subarray(0, 16);
  const k0 = normalKey(keys, 0x2c, y);
  const k1 = method === 0 ? k0 : normalKey(keys, 0x25, y);
  const out = Buffer.from(plain);
  enc(k0, baseIv(pid, 1), exh).copy(out, 0x200);
  const eStart = exeOff * 0x200;
  enc(k0, ivAt(baseIv(pid, 2), 0), exefs.subarray(0, 0x200)).copy(out, eStart);
  enc(k1, ivAt(baseIv(pid, 2), 0x200), code).copy(out, eStart + 0x200);
  enc(k0, ivAt(baseIv(pid, 2), 0x600), icon).copy(out, eStart + 0x600);
  enc(k1, baseIv(pid, 3), romfs).copy(out, romOff * 0x200);
  return { plain, enc: out };
}

(async () => {
  for (const method of [0, 1]) {
    const n = fakeNcch(method);
    // conteneur NCSD : en-tête 0x200 + une partition NCCH
    const ncsd = Buffer.alloc(0x200); ncsd.write('NCSD', 0x100, 'latin1');
    ncsd.writeUInt32LE(1, 0x120); ncsd.writeUInt32LE(n.enc.length / 0x200, 0x124);
    const input = path.join(tmp, `jeu${method}.3ds`);
    fs.writeFileSync(input, Buffer.concat([ncsd, n.enc]));
    const output = path.join(tmp, `jeu${method}.out.3ds`);
    const res = await decryptRom({ input, output, keysPath: path.join(tmp, 'aes_keys.txt') });
    assert.equal(res.alreadyClear, false);
    const got = fs.readFileSync(output);
    const want = Buffer.from(Buffer.concat([ncsd, n.plain]));
    want[0x200 + 0x188 + 3] = 0; want[0x200 + 0x188 + 7] = 0x04; // NoCrypto
    assert.ok(got.equals(want), `méthode ${method} : déchiffrement incorrect`);

    // déjà en clair -> simple copie
    const again = path.join(tmp, `jeu${method}.again.3ds`);
    assert.equal((await decryptRom({ input: output, output: again, keysPath: path.join(tmp, 'aes_keys.txt') })).alreadyClear, true);
    assert.ok(fs.readFileSync(again).equals(got));
    console.log(`✓ méthode ${method} OK`);
  }

  // mauvaises clés -> erreur claire, pas de fichier laissé
  const bad = path.join(tmp, 'mauvaises.txt');
  fs.writeFileSync(bad, `generator=${hex(rnd(16))}\nslot0x2CKeyX=${hex(rnd(16))}\nslot0x25KeyX=${hex(rnd(16))}\n`);
  const o = path.join(tmp, 'bad.out');
  await assert.rejects(decryptRom({ input: path.join(tmp, 'jeu1.3ds'), output: o, keysPath: bad }), /clés/i);
  assert.ok(!fs.existsSync(o));
  await assert.rejects(decryptRom({ input: path.join(tmp, 'aes_keys.txt'), output: o, keysPath: path.join(tmp, 'aes_keys.txt') }), /non reconnu/);

  // nom de sortie libre
  const p1 = freeOutputPath(tmp, path.join(tmp, 'Zelda.3ds'));
  assert.equal(path.basename(p1), 'Zelda (déchiffré).3ds');
  fs.writeFileSync(p1, '');
  assert.equal(path.basename(freeOutputPath(tmp, path.join(tmp, 'Zelda.3ds'))), 'Zelda (déchiffré 2).3ds');

  fs.rmSync(tmp, { recursive: true, force: true });
  console.log('\n✓ Déchiffreur 3DS : tout passe');
})().catch((e) => { console.error(e); process.exit(1); });

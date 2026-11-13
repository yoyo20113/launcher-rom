// Déchiffrement de ROMs 3DS (NCSD .3ds/.cci et NCCH .cxi), pour Azahar.
//
// Les clés ne sont PAS fournies : elles viennent du fichier `aes_keys.txt` de l'utilisateur
// (celui qu'Azahar lit dans son dossier `sysdata`, généré depuis sa propre console).
// Format attendu : une ligne `nom=valeur hexadécimale` par clé, avec au minimum
// `generator` et `slot0x2CKeyX` (+ `slot0x25KeyX`, `slot0x18KeyX`, `slot0x1BKeyX` pour les jeux récents).
const fs = require('fs');
const path = require('path');
const crypto = require('crypto');

const CHUNK = 4 * 1024 * 1024; // multiple de 16
const MASK = (1n << 128n) - 1n;
const rol = (v, n) => ((v << BigInt(n)) | (v >> BigInt(128 - n))) & MASK;
const toBig = (buf) => BigInt('0x' + buf.toString('hex'));
const toBuf = (v) => Buffer.from((v & MASK).toString(16).padStart(32, '0'), 'hex');

// Méthode de chiffrement (flags[3] du NCCH) -> slot du KeyX utilisé pour ExeFS (hors icône/bannière) et RomFS
const SLOT_BY_METHOD = { 0x00: 0x2c, 0x01: 0x25, 0x0a: 0x18, 0x0b: 0x1b };

/** Lit un aes_keys.txt : { generator, slots: { 0x2C: Buffer, … } } */
function parseKeys(text) {
  const out = { generator: null, slots: {} };
  for (const raw of text.split(/\r?\n/)) {
    const line = raw.trim();
    if (!line || line.startsWith('#') || line.startsWith('//')) continue;
    const m = /^([\w.]+)\s*=\s*([0-9a-f]{32})$/i.exec(line);
    if (!m) continue;
    const name = m[1].toLowerCase();
    const val = Buffer.from(m[2], 'hex');
    if (name === 'generator') out.generator = val;
    const s = /^slot0x([0-9a-f]{1,2})keyx$/i.exec(m[1]);
    if (s) out.slots[parseInt(s[1], 16)] = val;
  }
  return out;
}

function loadKeys(keysPath) {
  let text;
  try {
    text = fs.readFileSync(keysPath, 'utf8');
  } catch {
    throw new Error(`Fichier de clés illisible : ${keysPath}`);
  }
  const keys = parseKeys(text);
  if (!keys.generator || !keys.slots[0x2c]) {
    throw new Error("Le fichier de clés doit contenir au minimum « generator » et « slot0x2CKeyX » (aes_keys.txt de ta console).");
  }
  return keys;
}

/** Clé normale AES = ((KeyX <<< 2) ^ KeyY) + generator, puis <<< 87 */
function normalKey(keys, slot, keyY) {
  const x = keys.slots[slot];
  if (!x) throw new Error(`Clé manquante dans aes_keys.txt : slot0x${slot.toString(16).toUpperCase()}KeyX (nécessaire pour ce jeu).`);
  return toBuf(rol(((rol(toBig(x), 2) ^ toBig(keyY)) + toBig(keys.generator)) & MASK, 87));
}

/** IV de départ d'une région NCCH : ID de partition (big-endian) + type (1 exheader, 2 exefs, 3 romfs) */
function baseIv(partitionIdLE, type) {
  const iv = Buffer.alloc(16);
  Buffer.from(partitionIdLE).reverse().copy(iv, 0);
  iv[8] = type;
  return iv;
}
const ivAt = (base, byteOffset) => toBuf(toBig(base) + BigInt(Math.floor(byteOffset / 16)));

const ctr = (key, iv, data) => crypto.createDecipheriv('aes-128-ctr', key, iv).update(data);

async function readAt(fh, pos, len) {
  const buf = Buffer.alloc(len);
  const { bytesRead } = await fh.read(buf, 0, len, pos);
  return bytesRead === len ? buf : buf.subarray(0, bytesRead);
}

/**
 * Analyse un NCCH situé à `base` dans le fichier : renvoie ses régions à déchiffrer
 * (plages absolues avec clé + IV) ou null s'il est déjà en clair.
 */
async function planNcch(fh, base, keys) {
  const hdr = await readAt(fh, base, 0x200);
  if (hdr.length < 0x200 || hdr.toString('latin1', 0x100, 0x104) !== 'NCCH') return { skip: true };
  const flags = hdr.subarray(0x188, 0x190);
  const method = flags[3];
  const bits = flags[7];
  const unit = 0x200 << flags[6];
  if (bits & 0x04) return { alreadyClear: true, base };
  if (bits & 0x01) throw new Error('Ce jeu utilise une clé fixe (titre système ou de développement) : non pris en charge.');
  if (bits & 0x20) throw new Error("Ce jeu utilise le chiffrement avec seed (titre récent, eShop) : la seed n'est pas disponible, non pris en charge.");
  if (!(method in SLOT_BY_METHOD)) throw new Error(`Méthode de chiffrement NCCH inconnue : 0x${method.toString(16)}`);

  const keyY = hdr.subarray(0, 16);
  const pid = hdr.subarray(0x108, 0x110);
  const key0 = normalKey(keys, 0x2c, keyY);
  const key1 = method === 0 ? key0 : normalKey(keys, SLOT_BY_METHOD[method], keyY);

  const ranges = [];
  const add = (start, end, key, iv, from) => {
    if (end > start) ranges.push({ start, end, key, iv: ivAt(iv, start - from) });
  };

  // ExHeader : 0x800 octets juste après l'en-tête
  const exSize = hdr.readUInt32LE(0x180);
  if (exSize) add(base + 0x200, base + 0x200 + 0x800, key0, baseIv(pid, 1), base + 0x200);

  // ExeFS : en-tête + icône + bannière avec la clé 0x2C, le reste avec la clé secondaire
  const exeOff = hdr.readUInt32LE(0x1a0) * unit;
  const exeLen = hdr.readUInt32LE(0x1a4) * unit;
  if (exeLen) {
    const start = base + exeOff;
    const iv = baseIv(pid, 2);
    const exeHdr = ctr(key0, ivAt(iv, 0), await readAt(fh, start, 0x200));
    const files = [];
    for (let i = 0; i < 10; i++) {
      const name = exeHdr.toString('latin1', i * 16, i * 16 + 8).replace(/\0.*$/, '');
      const off = exeHdr.readUInt32LE(i * 16 + 8);
      const size = exeHdr.readUInt32LE(i * 16 + 12);
      if (name && size) files.push({ name, off: 0x200 + off, end: 0x200 + off + Math.ceil(size / 0x200) * 0x200 });
    }
    files.sort((a, b) => a.off - b.off);
    let pos = 0;
    const seg = (to, key) => {
      if (to > pos) add(start + pos, start + to, key, iv, start);
      pos = Math.max(pos, to);
    };
    seg(0x200, key0);
    for (const f of files) {
      if (f.off < pos || f.end > exeLen) throw new Error("ExeFS invalide (fichier corrompu ou clés incorrectes).");
      seg(f.off, key0);
      seg(f.end, method === 0 || f.name === 'icon' || f.name === 'banner' ? key0 : key1);
    }
    seg(exeLen, key0);
    // Contrôle : un ExeFS bien déchiffré contient forcément un « .code » ou un nom lisible
    if (!files.length || files.some((f) => !/^[\x20-\x7e]+$/.test(f.name))) {
      throw new Error("Les clés ne correspondent pas à ce jeu (ExeFS illisible après déchiffrement). Vérifie ton aes_keys.txt.");
    }
  }

  // RomFS : clé secondaire
  const romOff = hdr.readUInt32LE(0x1b0) * unit;
  const romLen = hdr.readUInt32LE(0x1b4) * unit;
  if (romLen) add(base + romOff, base + romOff + romLen, key1, baseIv(pid, 3), base + romOff);

  return { base, ranges };
}

/** Liste des NCCH du fichier : [{ base }] (NCSD : jusqu'à 8 partitions) */
async function listNcch(fh, size) {
  const head = await readAt(fh, 0, 0x200);
  const magic = head.toString('latin1', 0x100, 0x104);
  if (magic === 'NCCH') return [0];
  if (magic === 'NCSD') {
    const unit = 0x200 << head[0x18e];
    const bases = [];
    for (let i = 0; i < 8; i++) {
      const off = head.readUInt32LE(0x120 + i * 8) * unit;
      const len = head.readUInt32LE(0x124 + i * 8) * unit;
      if (len && off + 0x200 <= size) bases.push(off);
    }
    return bases;
  }
  if (head.length >= 4 && head.readUInt32LE(0) === 0x2020) {
    throw new Error("Les fichiers .cia ne sont pas pris en charge : utilise une ROM .3ds / .cci / .cxi.");
  }
  throw new Error('Fichier non reconnu : ce n\'est pas une ROM 3DS (.3ds, .cci ou .cxi).');
}

/**
 * Déchiffre `input` vers `output`. Renvoie { alreadyClear } ; si la ROM est déjà
 * en clair, le fichier est simplement copié.
 */
async function decryptRom({ input, output, keysPath, onProgress = () => {} }) {
  const keys = loadKeys(keysPath);
  const src = await fs.promises.open(input, 'r');
  let dst;
  try {
    const { size } = await src.stat();
    const bases = await listNcch(src, size);
    if (!bases.length) throw new Error('Aucune partition NCCH trouvée dans ce fichier.');

    const plans = [];
    for (const b of bases) plans.push(await planNcch(src, b, keys));
    const real = plans.filter((p) => !p.skip);
    if (!real.length) throw new Error('Aucune partition NCCH valide dans ce fichier.');
    const alreadyClear = real.every((p) => p.alreadyClear);
    const ranges = real.flatMap((p) => p.ranges || []).sort((a, b) => a.start - b.start);

    dst = await fs.promises.open(output, 'w');
    let done = 0;
    const tick = (n) => {
      done += n;
      onProgress({ done, total: size, pct: (done / size) * 100 });
    };
    const copy = async (from, to) => {
      for (let pos = from; pos < to; pos += CHUNK) {
        const buf = await readAt(src, pos, Math.min(CHUNK, to - pos));
        await dst.write(buf, 0, buf.length, pos);
        tick(buf.length);
      }
    };

    let pos = 0;
    for (const r of ranges) {
      await copy(pos, r.start);
      for (let p = r.start; p < r.end; p += CHUNK) {
        const buf = await readAt(src, p, Math.min(CHUNK, r.end - p));
        const out = ctr(r.key, ivAt(r.iv, p - r.start), buf);
        await dst.write(out, 0, out.length, p);
        tick(out.length);
      }
      pos = r.end;
    }
    await copy(pos, size);

    // Marque les partitions comme « non chiffrées » (NoCrypto) pour l'émulateur
    for (const p of real) {
      if (p.alreadyClear) continue;
      const flags = await readAt(src, p.base + 0x188, 8);
      flags[3] = 0;
      flags[7] = (flags[7] & ~(0x01 | 0x20)) | 0x04;
      await dst.write(flags, 0, 8, p.base + 0x188);
    }
    await dst.close();
    dst = null;
    return { alreadyClear, size };
  } catch (err) {
    await dst?.close().catch(() => {});
    fs.rmSync(output, { force: true });
    throw err;
  } finally {
    await src.close();
  }
}

/** Cherche un aes_keys.txt dans les dossiers donnés (Azahar : <dossier>/user/sysdata/aes_keys.txt). */
function findKeysFile(dirs) {
  const SKIP = new Set(['roms', 'games', 'nand', 'sdmc', 'shaders', 'cache']);
  const walk = (dir, depth) => {
    let entries;
    try {
      entries = fs.readdirSync(dir, { withFileTypes: true });
    } catch {
      return null;
    }
    for (const e of entries) if (e.isFile() && e.name.toLowerCase() === 'aes_keys.txt') return path.join(dir, e.name);
    if (depth >= 4) return null;
    for (const e of entries) {
      if (e.isDirectory() && !SKIP.has(e.name.toLowerCase())) {
        const r = walk(path.join(dir, e.name), depth + 1);
        if (r) return r;
      }
    }
    return null;
  };
  for (const d of dirs) {
    if (!d) continue;
    const r = walk(d, 0);
    if (r) return r;
  }
  // Emplacement standard d'Azahar installé « à la main »
  const roaming = process.env.APPDATA && path.join(process.env.APPDATA, 'Azahar', 'sysdata', 'aes_keys.txt');
  return roaming && fs.existsSync(roaming) ? roaming : null;
}

/** Chemin de sortie libre : « Nom (déchiffré).3ds », puis « (2) », « (3) »… */
function freeOutputPath(dir, inputPath) {
  const ext = path.extname(inputPath);
  const base = path.basename(inputPath, ext).replace(/\s*\(déchiffré\)$/i, '');
  let p = path.join(dir, `${base} (déchiffré)${ext}`);
  for (let i = 2; fs.existsSync(p); i++) p = path.join(dir, `${base} (déchiffré ${i})${ext}`);
  return p;
}

module.exports = { decryptRom, parseKeys, loadKeys, normalKey, findKeysFile, freeOutputPath, baseIv, ivAt };

// Lecture de ce qui identifie une ROM dans son contenu, sans se fier à son nom de fichier.
//
//   readRomInfo(fichier, console) -> { crc, crcAlt, serial, sha1, titleId, shortName, hints, inner }
//     crc / crcAlt : CRC32 du jeu (cartouches ; crcAlt = sans en-tête de copieur / dans l'ordre .z64)
//     serial       : code du jeu lu dans l'en-tête (GALE, SLUS-00708, CTR-P-AXCE, NO7P…)
//     sha1         : empreinte du disque gardée dans l'en-tête d'un .chd (PS2, PSP)
//     titleId      : id de titre Switch (nom de fichier ou ticket du .nsp)
//     shortName    : nom court d'un jeu d'arcade (sf2ce)
//     hints        : titres lus dans la ROM (bannière DS, en-tête GameCube…), pour la recherche par nom
//     inner        : nom du fichier dans une archive .zip / .7z (souvent le nom officiel)
//
//   sniffSystem(fichier) -> console d'un .iso / .bin / .chd… rangé hors d'un dossier de console, ou null
//
// Tout est lu en quelques petites lectures, sauf le CRC des cartouches (fichier entier, 64 Mo au plus).
const fs = require('fs');
const path = require('path');
const zlib = require('zlib');
const { execFile } = require('child_process');

const MAX_CRC_BYTES = 64 * 1024 * 1024;
const CHUNK = 8 * 1024 * 1024;
const CARTRIDGE = new Set(['nes', 'snes', 'n64', 'gb', 'gbc', 'gba', 'megadrive', 'mastersystem', 'gamegear']);
const NOT_ROMS = new Set(['.txt', '.nfo', '.diz', '.xml', '.dat', '.jpg', '.png', '.pdf', '.htm', '.html', '.url', '.sav', '.srm']);

// ---------- CRC32 ----------
let TABLE = null;
function crcJs(buf, prev = 0) {
  if (!TABLE) {
    TABLE = new Int32Array(256);
    for (let n = 0; n < 256; n++) {
      let c = n;
      for (let k = 0; k < 8; k++) c = c & 1 ? 0xedb88320 ^ (c >>> 1) : c >>> 1;
      TABLE[n] = c;
    }
  }
  let c = ~prev;
  for (let i = 0; i < buf.length; i++) c = TABLE[(c ^ buf[i]) & 0xff] ^ (c >>> 8);
  return ~c >>> 0;
}
const crc32 = typeof zlib.crc32 === 'function' ? (buf, prev = 0) => zlib.crc32(buf, prev) : crcJs;
const hex8 = (n) => (n >>> 0).toString(16).toUpperCase().padStart(8, '0');

// ---------- lecture ----------
function openFile(file) {
  const fd = fs.openSync(file, 'r');
  const size = fs.fstatSync(fd).size;
  return {
    size,
    read(pos, len) {
      if (pos < 0 || pos >= size) return Buffer.alloc(0);
      const b = Buffer.alloc(Math.min(len, size - pos));
      const n = fs.readSync(fd, b, 0, b.length, pos);
      return n < b.length ? b.subarray(0, n) : b;
    },
    close() { try { fs.closeSync(fd); } catch { /* déjà fermé */ } },
  };
}
function withFile(file, fn) {
  let f;
  try {
    f = openFile(file);
    return fn(f);
  } catch {
    return null;
  } finally {
    f?.close();
  }
}

/** Texte lisible d'un champ d'en-tête (ASCII, arrêté au premier octet nul). */
const ascii = (buf) => {
  const end = buf.indexOf(0);
  return buf.subarray(0, end < 0 ? buf.length : end).toString('latin1').replace(/[^\x20-\x7e\xa0-\xff]/g, ' ').replace(/\s+/g, ' ').trim();
};
const code4 = (buf) => {
  const s = buf.toString('latin1');
  return /^[A-Z0-9]{4}$/.test(s) ? s : null;
};
const utf16 = (buf) => {
  const end = (() => { for (let i = 0; i + 1 < buf.length; i += 2) if (!buf[i] && !buf[i + 1]) return i; return buf.length - (buf.length % 2); })();
  return buf.subarray(0, end).toString('utf16le');
};

// ---------- cartouches ----------
/** Remet une ROM N64 dans l'ordre des octets « .z64 » (big-endian). */
function n64ToBigEndian(buf) {
  if (buf.length < 4) return buf;
  const head = buf.readUInt32BE(0);
  if (head === 0x80371240) return buf;
  const out = Buffer.from(buf);
  if (head === 0x37804012) {
    for (let i = 0; i + 1 < out.length; i += 2) { out[i] = buf[i + 1]; out[i + 1] = buf[i]; }
    return out;
  }
  if (head === 0x40123780) {
    for (let i = 0; i + 3 < out.length; i += 4) { out[i] = buf[i + 3]; out[i + 1] = buf[i + 2]; out[i + 2] = buf[i + 1]; out[i + 3] = buf[i]; }
    return out;
  }
  return buf;
}

/** CRC du fichier entier (et sans en-tête de copieur / remis en .z64), titre et code lus dans l'en-tête. */
function cartridgeInfo(f, system) {
  const out = {};
  const head = f.read(0, 0x200);
  if (system === 'n64') {
    const h = n64ToBigEndian(head.subarray(0, 0x40));
    out.serial = h.length >= 0x3f ? code4(h.subarray(0x3b, 0x3f)) : null;
    out.hints = [ascii(h.subarray(0x20, 0x34))];
  } else if (system === 'gba') {
    out.serial = code4(head.subarray(0xac, 0xb0));
    out.hints = [ascii(head.subarray(0xa0, 0xac))];
  } else if (system === 'gb' || system === 'gbc') {
    out.hints = [ascii(head.subarray(0x134, 0x143))];
  } else if (system === 'megadrive') {
    const h = f.read(0x100, 0x100);
    if (h.subarray(0, 4).toString('latin1') === 'SEGA' || h.subarray(1, 5).toString('latin1') === 'SEGA') {
      out.hints = [ascii(h.subarray(0x50, 0x80)), ascii(h.subarray(0x20, 0x50))];
    }
  } else if (system === 'snes') {
    const skip = f.size % 1024 === 512 ? 512 : 0;
    for (const at of [0x7fc0, 0xffc0, 0x40ffc0]) {
      const h = f.read(skip + at, 0x20);
      if (h.length < 0x20) continue;
      if (((h.readUInt16LE(0x1c) + h.readUInt16LE(0x1e)) & 0xffff) === 0xffff) { out.hints = [ascii(h.subarray(0, 21))]; break; }
    }
  }
  if (f.size > MAX_CRC_BYTES || f.size === 0) return out;
  // NES : No-Intro donne le CRC avec l'en-tête iNES (.nes) et sans (.unh) ; SNES : sans l'en-tête de copieur
  const skip = system === 'nes' && head.subarray(0, 4).toString('latin1') === 'NES\x1a' ? 16
    : system === 'snes' && f.size % 1024 === 512 ? 512 : 0;
  if (system === 'n64' && head.length >= 4 && head.readUInt32BE(0) !== 0x80371240) {
    const whole = f.read(0, f.size);
    out.crc = hex8(crc32(whole));
    out.crcAlt = hex8(crc32(n64ToBigEndian(whole)));
    return out;
  }
  let all = 0;
  let tail = 0;
  for (let pos = 0; pos < f.size; pos += CHUNK) {
    const b = f.read(pos, CHUNK);
    all = crc32(b, all);
    if (skip) tail = crc32(pos === 0 ? b.subarray(skip) : b, tail);
  }
  out.crc = hex8(all);
  if (skip) out.crcAlt = hex8(tail);
  return out;
}

// ---------- archives ----------
/** Entrées d'un .zip (sommaire en fin de fichier) : [{ name, size, crc }], sans rien décompresser. */
function zipEntries(f) {
  const tailLen = Math.min(f.size, 65536 + 22);
  const tail = f.read(f.size - tailLen, tailLen);
  const at = tail.lastIndexOf(Buffer.from([0x50, 0x4b, 0x05, 0x06]));
  if (at < 0) return [];
  const count = tail.readUInt16LE(at + 10);
  const cdSize = tail.readUInt32LE(at + 12);
  const cdOff = tail.readUInt32LE(at + 16);
  const cd = f.read(cdOff, cdSize);
  const out = [];
  let p = 0;
  for (let i = 0; i < count && p + 46 <= cd.length; i++) {
    if (cd.readUInt32LE(p) !== 0x02014b50) break;
    const nameLen = cd.readUInt16LE(p + 28);
    const name = cd.subarray(p + 46, p + 46 + nameLen).toString(cd.readUInt16LE(p + 8) & 0x800 ? 'utf8' : 'latin1');
    out.push({ name, crc: hex8(cd.readUInt32LE(p + 16)), size: cd.readUInt32LE(p + 24) });
    p += 46 + nameLen + cd.readUInt16LE(p + 30) + cd.readUInt16LE(p + 32);
  }
  return out;
}

/** Entrées d'un .7z, listées par 7-Zip (le sommaire est compressé). */
function sevenZipEntries(file) {
  let bin;
  try { bin = require('7zip-bin').path7za; } catch { return Promise.resolve([]); }
  if (bin.includes('app.asar')) bin = bin.replace('app.asar', 'app.asar.unpacked');
  return new Promise((resolve) => {
    execFile(bin, ['l', '-slt', '-sccUTF-8', file], { timeout: 20000, maxBuffer: 8 * 1024 * 1024, windowsHide: true }, (err, stdout) => {
      if (err) return resolve([]);
      const out = [];
      for (const block of String(stdout).split(/\r?\n\r?\n/)) {
        const v = (k) => block.match(new RegExp(`^${k} = (.*)$`, 'm'))?.[1]?.trim();
        if (!v('Path') || v('Folder') === '+' || !v('CRC')) continue;
        out.push({ name: v('Path'), size: Number(v('Size')) || 0, crc: v('CRC').toUpperCase().padStart(8, '0') });
      }
      resolve(out);
    });
  });
}

/** Le fichier de jeu d'une archive : le plus gros qui n'est pas un texte ou une image. */
function mainEntry(entries) {
  return entries.filter((e) => !NOT_ROMS.has(path.extname(e.name).toLowerCase()) && !e.name.endsWith('/'))
    .sort((a, b) => b.size - a.size)[0] || null;
}

// ---------- disques : secteurs ISO 9660 ----------
/**
 * Lecteur de secteurs de 2048 octets d'une image de disque : .iso, .bin brut (2352 octets / secteur),
 * .cso (PSP / PS2, blocs compressés). null si le format n'est pas reconnu.
 */
function sectorReader(f) {
  const head = f.read(0, 0x20);
  if (head.length < 0x18) return null;
  // CSO : « CISO », taille d'en-tête 0x18
  if (head.subarray(0, 4).toString('latin1') === 'CISO' && head.readUInt32LE(4) <= 0x18) {
    const total = Number(head.readBigUInt64LE(8));
    const block = head.readUInt32LE(16);
    const align = head[21];
    if (!block || block > 1 << 20) return null;
    const blocks = Math.ceil(total / block);
    const cache = new Map();
    const readBlock = (b) => {
      if (b >= blocks) return null;
      if (cache.has(b)) return cache.get(b);
      const idx = f.read(0x18 + b * 4, 8);
      if (idx.length < 8) return null;
      const a = idx.readUInt32LE(0);
      const n = idx.readUInt32LE(4);
      const pos = (a & 0x7fffffff) * 2 ** align;
      const len = (n & 0x7fffffff) * 2 ** align - pos;
      let data = f.read(pos, a & 0x80000000 ? block : len);
      if (!(a & 0x80000000)) { try { data = zlib.inflateRawSync(data); } catch { data = null; } }
      cache.set(b, data);
      return data;
    };
    return (lba) => {
      const off = lba * 2048;
      const b = readBlock(Math.floor(off / block));
      return b ? b.subarray(off % block, (off % block) + 2048) : null;
    };
  }
  // Image brute d'un CD : motif de synchro, puis mode 1 (données à +16) ou mode 2 (à +24)
  const sync = Buffer.from([0, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 0]);
  if (head.subarray(0, 12).equals(sync)) {
    const skip = head[15] === 2 ? 24 : 16;
    return (lba) => f.read(lba * 2352 + skip, 2048);
  }
  return (lba) => f.read(lba * 2048, 2048);
}

/** Fichier d'un disque ISO 9660 (chemin en majuscules, « / » entre dossiers), ou null. */
function isoFile(read, wanted, max = 65536) {
  const pvd = read(16);
  if (!pvd || pvd.length < 190 || pvd.subarray(1, 6).toString('latin1') !== 'CD001') return null;
  let extent = pvd.readUInt32LE(156 + 2);
  let size = pvd.readUInt32LE(156 + 10);
  const parts = wanted.toUpperCase().split('/');
  for (let i = 0; i < parts.length; i++) {
    let found = null;
    for (let s = 0; s * 2048 < Math.min(size, 64 * 2048) && !found; s++) {
      const sec = read(extent + s);
      if (!sec) return null;
      for (let p = 0; p < sec.length;) {
        const len = sec[p];
        if (!len) break;
        const nameLen = sec[p + 32];
        const name = sec.subarray(p + 33, p + 33 + nameLen).toString('latin1').replace(/;\d+$/, '').replace(/\.$/, '').toUpperCase();
        if (name === parts[i]) { found = { extent: sec.readUInt32LE(p + 2), size: sec.readUInt32LE(p + 10), dir: !!(sec[p + 25] & 2) }; break; }
        p += len;
      }
    }
    if (!found) return null;
    if (i < parts.length - 1) {
      if (!found.dir) return null;
      ({ extent, size } = found);
      continue;
    }
    const chunks = [];
    for (let s = 0; s * 2048 < Math.min(found.size, max); s++) {
      const sec = read(found.extent + s);
      if (!sec) break;
      chunks.push(sec);
    }
    return Buffer.concat(chunks).subarray(0, Math.min(found.size, max));
  }
  return null;
}

/** Numéro de série de SYSTEM.CNF (« BOOT2 = cdrom0:\SLUS_203.12;1 » -> SLUS-20312, ps2). */
function systemCnf(buf) {
  const text = buf.toString('latin1');
  const m = text.match(/^\s*(BOOT2?)\s*=\s*[^\r\n]*?([A-Z]{4})[_-](\d{3})\.?(\d{2})/im);
  if (!m) return null;
  return { serial: `${m[2].toUpperCase()}-${m[3]}${m[4]}`, system: m[1].toUpperCase() === 'BOOT2' ? 'ps2' : 'ps1' };
}

/** Champs d'un PARAM.SFO (PSP, EBOOT.PBP) : { DISC_ID, TITLE… }. */
function paramSfo(buf) {
  if (!buf || buf.length < 20 || buf.readUInt32BE(0) !== 0x00505346) return {};
  const keys = buf.readUInt32LE(8);
  const data = buf.readUInt32LE(12);
  const count = buf.readUInt32LE(16);
  const out = {};
  for (let i = 0; i < count && 20 + i * 16 + 16 <= buf.length; i++) {
    const e = 20 + i * 16;
    const kOff = buf.readUInt16LE(e);
    const fmt = buf.readUInt16LE(e + 2);
    const len = buf.readUInt32LE(e + 4);
    const dOff = buf.readUInt32LE(e + 12);
    const key = ascii(buf.subarray(keys + kOff, keys + kOff + 64));
    const v = buf.subarray(data + dOff, data + dOff + len);
    out[key] = fmt === 0x0404 ? (v.length >= 4 ? v.readUInt32LE(0) : 0) : v.toString('utf8').replace(/\0.*$/s, '').trim();
  }
  return out;
}
const dashSerial = (id) => (/^[A-Z]{4}\d{5}$/.test(id || '') ? `${id.slice(0, 4)}-${id.slice(4)}` : id || null);

/** PS1 / PS2 / PSP depuis une image ISO 9660 (iso, bin, cso). */
function discInfo(f) {
  const read = sectorReader(f);
  if (!read) return null;
  const sfo = paramSfo(isoFile(read, 'PSP_GAME/PARAM.SFO'));
  if (sfo.DISC_ID) return { system: 'psp', serial: dashSerial(sfo.DISC_ID), hints: [sfo.TITLE].filter(Boolean) };
  const umd = isoFile(read, 'UMD_DATA.BIN', 64);
  if (umd) {
    const id = umd.toString('latin1').split('|')[0].trim().replace('-', '');
    if (/^[A-Z]{4}\d{5}$/.test(id)) return { system: 'psp', serial: dashSerial(id) };
  }
  const cnf = isoFile(read, 'SYSTEM.CNF', 4096);
  return cnf ? systemCnf(cnf) : null;
}

/** EBOOT.PBP (jeu PS1 converti pour PSP, ou jeu PSP) : PARAM.SFO en tête de fichier. */
function pbpInfo(f) {
  const h = f.read(0, 0x28);
  if (h.length < 0x28 || h.readUInt32BE(0) !== 0x00504250) return null;
  const sfo = paramSfo(f.read(h.readUInt32LE(8), h.readUInt32LE(12) - h.readUInt32LE(8)));
  if (!sfo.DISC_ID) return null;
  return { serial: dashSerial(sfo.DISC_ID), hints: [sfo.TITLE].filter(Boolean), system: sfo.CATEGORY === 'ME' ? 'ps1' : 'psp' };
}

/** En-tête d'un .chd : empreinte SHA-1 des données du disque (= celle de l'.iso pour un DVD). */
function chdInfo(f) {
  const h = f.read(0, 124);
  if (h.subarray(0, 8).toString('latin1') !== 'MComprHD') return null;
  const version = h.readUInt32BE(12);
  const at = version === 5 ? 64 : version === 4 ? 88 : null;
  return at == null ? null : { sha1: h.subarray(at, at + 20).toString('hex').toUpperCase() };
}

// ---------- GameCube / Wii ----------
/** Position de l'en-tête du disque selon le format (.iso, .wbfs, .rvz, .ciso, .gcz). */
function gcHeader(f) {
  const magic = f.read(0, 4);
  const m = magic.toString('latin1');
  if (m === 'WBFS') return f.read(0x200, 0x60);
  if (m === 'RVZ\x01' || m === 'WIA\x01') return f.read(0x58, 0x60);
  if (m === 'CISO') return f.read(0x8000, 0x60);
  if (magic.length === 4 && magic.readUInt32LE(0) === 0xb10bc001) {
    // .gcz : premier bloc, compressé (zlib) sauf si le bit de poids fort est mis
    const h = f.read(0, 32);
    const blocks = h.readUInt32LE(28);
    const ptrs = f.read(32, 16);
    const p0 = ptrs.readBigUInt64LE(0);
    const raw = !!(p0 & (1n << 63n));
    const start = Number(p0 & ~(1n << 63n));
    const next = blocks > 1 ? Number(ptrs.readBigUInt64LE(8) & ~(1n << 63n)) : Number(h.readBigUInt64LE(8));
    const base = 32 + blocks * 12;
    const data = f.read(base + start, next - start);
    try { return (raw ? data : zlib.inflateSync(data)).subarray(0, 0x60); } catch { return null; }
  }
  return f.read(0, 0x60);
}
/** { system, id6, serial (4 caractères), hint } d'après l'en-tête d'un disque GameCube / Wii. */
function gcInfo(f) {
  const h = gcHeader(f);
  if (!h || h.length < 0x60) return null;
  const wii = h.readUInt32BE(0x18) === 0x5d1c9ea3;
  const gc = h.readUInt32BE(0x1c) === 0xc2339f3d;
  if (!wii && !gc) return null;
  const id = h.subarray(0, 6).toString('latin1');
  if (!/^[A-Z0-9]{6}$/.test(id)) return null;
  return { system: wii ? 'wii' : 'gamecube', serial: id.slice(0, 4), id6: id, hints: [ascii(h.subarray(0x20, 0x60))] };
}

// ---------- 3DS ----------
function ncchCode(f, at) {
  const h = f.read(at + 0x100, 0x60);
  if (h.subarray(0, 4).toString('latin1') !== 'NCCH') return null;
  const code = ascii(h.subarray(0x50, 0x60));
  return /^[A-Z]{3}-[A-Z]-[A-Z0-9]{4}$/.test(code) ? code : null;
}
const align64 = (n) => Math.ceil(n / 64) * 64;
function n3dsInfo(f, ext) {
  if (ext === '.3dsx') {
    const h = f.read(0, 0x28);
    if (h.subarray(0, 4).toString('latin1') !== '3DSX' || h.readUInt16LE(4) <= 0x20) return null;
    const smdh = f.read(h.readUInt32LE(0x20), 0x2000);
    if (smdh.subarray(0, 4).toString('latin1') !== 'SMDH') return null;
    const title = (lang) => utf16(smdh.subarray(8 + lang * 0x200 + 0x80, 8 + lang * 0x200 + 0x180)).replace(/\s+/g, ' ').trim();
    return { hints: [title(2), title(1)].filter(Boolean) }; // français, anglais
  }
  if (ext === '.cxi') return { serial: ncchCode(f, 0) };
  if (ext === '.cia') {
    const h = f.read(0, 0x20);
    const at = align64(h.readUInt32LE(0)) + align64(h.readUInt32LE(8)) + align64(h.readUInt32LE(12)) + align64(h.readUInt32LE(16));
    return { serial: ncchCode(f, at) };
  }
  const h = f.read(0x100, 0x28);
  if (h.subarray(0, 4).toString('latin1') !== 'NCSD') return null;
  return { serial: ncchCode(f, h.readUInt32LE(0x20) * 0x200) };
}

// ---------- DS ----------
function ndsInfo(f) {
  const h = f.read(0, 0x70);
  if (h.length < 0x70) return null;
  const out = { serial: code4(h.subarray(0x0c, 0x10)), hints: [] };
  const banner = h.readUInt32LE(0x68);
  if (banner) {
    // Titres de la bannière (UTF-16) : français puis anglais ; dernière ligne = éditeur
    const b = f.read(banner, 0x540);
    for (const at of [0x440, 0x340]) {
      if (b.length < at + 0x100) continue;
      const lines = utf16(b.subarray(at, at + 0x100)).split('\n').map((l) => l.trim()).filter(Boolean);
      if (lines.length > 1) lines.pop();
      if (lines.length) out.hints.push(lines.join(' '));
    }
  }
  out.hints.push(ascii(h.subarray(0, 12)));
  return out;
}

// ---------- Dreamcast ----------
function ipBin(buf) {
  if (!buf || buf.subarray(0, 15).toString('latin1') !== 'SEGA SEGAKATANA') return null;
  return { serial: ascii(buf.subarray(0x40, 0x4a)).replace(/\s+/g, ''), hints: [ascii(buf.subarray(0x80, 0x100))] };
}
function gdiInfo(file) {
  const lines = fs.readFileSync(file, 'utf8').split(/\r?\n/).slice(1);
  for (const line of lines) {
    const m = line.trim().match(/^3\s+\d+\s+\d+\s+(\d+)\s+(?:"([^"]+)"|(\S+))/);
    if (!m) continue;
    const track = path.resolve(path.dirname(file), m[2] || m[3]);
    return withFile(track, (f) => ipBin(f.read(Number(m[1]) === 2352 ? 16 : 0, 0x100)));
  }
  return null;
}

// ---------- Switch ----------
/** Id de titre Switch de base dans un nom (« Jeu [0100ABCD12345000][v0] ») ; mises à jour / DLC -> jeu de base. */
function switchTitleId(name) {
  const m = String(name).match(/\b(0100[0-9a-f]{9})[0-9a-f]{3}\b/i);
  return m ? `${m[1]}000`.toUpperCase() : null;
}
/** Id de titre d'un .nsp / .nsz : nom du ticket (<id de titre><génération de clé>.tik) dans la liste des fichiers. */
function nspTitleId(f) {
  const h = f.read(0, 16);
  if (h.subarray(0, 4).toString('latin1') !== 'PFS0') return null;
  const count = h.readUInt32LE(4);
  const strSize = h.readUInt32LE(8);
  if (count > 2000) return null;
  const names = f.read(16 + count * 24, strSize).toString('latin1').split('\0');
  for (const n of names) {
    const m = n.match(/^(0100[0-9a-f]{12})[0-9a-f]{16}\.tik$/i);
    if (m) return switchTitleId(m[1]);
  }
  return null;
}

// ---------- point d'entrée ----------
const clean = (o) => {
  if (!o) return {};
  const out = {};
  for (const [k, v] of Object.entries(o)) {
    if (v == null || v === '') continue;
    if (Array.isArray(v)) { const l = [...new Set(v.filter((x) => x && String(x).trim().length > 1))]; if (l.length) out[k] = l; } else out[k] = v;
  }
  return out;
};

/** Premier fichier d'un .cue (FILE "…") ou d'un .m3u. */
function firstReferenced(file, ext) {
  const text = fs.readFileSync(file, 'utf8');
  for (const line of text.split(/\r?\n/)) {
    const t = line.trim();
    const ref = ext === '.cue' ? t.match(/^FILE\s+(?:"([^"]+)"|(\S+))/i)?.slice(1).find(Boolean)
      : t && !t.startsWith('#') ? t : null;
    if (ref) return path.resolve(path.dirname(file), ref);
  }
  return null;
}

/**
 * Ce que le contenu de la ROM dit d'elle (voir l'en-tête du fichier). Ne lève jamais d'erreur :
 * un fichier illisible donne {}.
 */
async function readRomInfo(file, system, depth = 0) {
  const ext = path.extname(file).toLowerCase();
  const base = path.basename(file, path.extname(file));
  try {
    if (system === 'arcade') return { shortName: base.toLowerCase() };
    if (system === 'switch') {
      const fromName = switchTitleId(base);
      if (fromName) return { titleId: fromName };
      return clean({ titleId: ['.nsp', '.nsz'].includes(ext) ? withFile(file, nspTitleId) : null });
    }
    if (system === 'wiiu') {
      if (ext !== '.rpx') return {};
      const xml = fs.readFileSync(path.join(path.dirname(file), '..', 'meta', 'meta.xml'), 'utf8');
      const code = xml.match(/<product_code[^>]*>\s*WUP-[A-Z]-([A-Z0-9]{4})\s*</)?.[1];
      const names = ['fr', 'en'].map((l) => xml.match(new RegExp(`<longname_${l}[^>]*>([^<]+)</longname_${l}>`))?.[1].replace(/\s+/g, ' ').trim());
      return clean({ serial: code, hints: names });
    }
    if (depth < 2 && (ext === '.m3u' || ext === '.cue')) {
      const ref = firstReferenced(file, ext);
      if (!ref || !fs.existsSync(ref)) return {};
      return readRomInfo(ref, system, depth + 1);
    }
    if (system === 'dreamcast') return clean(ext === '.gdi' ? gdiInfo(file) : null);
    if (ext === '.zip' || ext === '.7z') {
      if (!CARTRIDGE.has(system) && system !== 'nds') return {};
      const entries = ext === '.zip' ? withFile(file, zipEntries) || [] : await sevenZipEntries(file);
      const e = mainEntry(entries);
      return clean(e && { crc: e.crc, inner: path.basename(e.name, path.extname(e.name)) });
    }
    if (ext === '.chd') return clean(withFile(file, chdInfo));
    if (CARTRIDGE.has(system)) return clean(withFile(file, (f) => cartridgeInfo(f, system)));
    if (system === 'nds') return clean(withFile(file, ndsInfo));
    if (system === '3ds') return clean(withFile(file, (f) => n3dsInfo(f, ext)));
    if (system === 'gamecube' || system === 'wii') return clean(withFile(file, gcInfo));
    if (ext === '.pbp') return clean(withFile(file, pbpInfo));
    if (['ps1', 'ps2', 'psp'].includes(system)) return clean(withFile(file, discInfo));
  } catch { /* fichier illisible ou format inattendu : rien d'identifié */ }
  return {};
}

/** Console d'une image de disque d'après son contenu (formats partagés rangés hors d'un dossier de console). */
function sniffSystem(file) {
  const ext = path.extname(file).toLowerCase();
  try {
    if (ext === '.cue' || ext === '.m3u') {
      const ref = firstReferenced(file, ext);
      return ref && fs.existsSync(ref) && path.extname(ref).toLowerCase() !== ext ? sniffSystem(ref) : null;
    }
    if (ext === '.pbp') return withFile(file, pbpInfo)?.system || null;
    if (!['.iso', '.bin', '.img', '.cso', '.ciso', '.rvz', '.gcz', '.wbfs'].includes(ext)) return null;
    return withFile(file, (f) => gcInfo(f)?.system || discInfo(f)?.system || null);
  } catch {
    return null;
  }
}

module.exports = { readRomInfo, sniffSystem, crc32, n64ToBigEndian, zipEntries, switchTitleId, isoFile, sectorReader, paramSfo };

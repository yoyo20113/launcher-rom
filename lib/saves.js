// Export / import des sauvegardes de tous les jeux, dans un zip rangé ainsi :
//   Saves/<console>/<jeu>/<fichier de sauvegarde>
//
// Chaque émulateur range ses sauvegardes à sa façon. Deux familles sont gérées :
//  - par nom de ROM (« <rom>.srm », « <rom>.sav », états « <rom>.state1 »…), à côté de la ROM ou dans les dossiers
//    saves / states de RetroArch (et Saves de Snes9x) ;
//  - par identifiant du jeu, lu dans la ROM : Wii (Dolphin), PSP (PPSSPP), 3DS (Azahar / Citra), Wii U (Cemu, jeu décompressé).
// Les cartes mémoire partagées (PS1, PS2, GameCube, VMU Dreamcast) ne sont pas liées à un jeu : elles vont dans
// « (Cartes mémoire) » de leur console.
// Pas de dépendance : le zip est écrit et lu ici avec zlib.
const fs = require('fs');
const path = require('path');
const zlib = require('zlib');
const { SYSTEMS, byId } = require('./systems');
const { profileForExe } = require('./profiles');
const { SPECS } = require('./userdata');

const ROOT = 'Saves';
const CARDS = '(Cartes mémoire)';
// Fin d'un nom de sauvegarde liée au nom de la ROM
const SUFFIX = /(\.(?:srm|sav|dsv|eep|fla|mpk|sra|rtc|mcr|nv)|\.state\d*|\.state\.auto)$/i;
const NAME_SYSTEMS_DIRS = { RetroArch: { save: 'saves', state: 'states' } };

// ---------- Zip ----------
const CRC_TABLE = (() => {
  const t = new Uint32Array(256);
  for (let n = 0; n < 256; n++) {
    let c = n;
    for (let k = 0; k < 8; k++) c = c & 1 ? 0xedb88320 ^ (c >>> 1) : c >>> 1;
    t[n] = c >>> 0;
  }
  return t;
})();
function crc32(buf) {
  let c = 0xffffffff;
  for (let i = 0; i < buf.length; i++) c = CRC_TABLE[(c ^ buf[i]) & 0xff] ^ (c >>> 8);
  return (c ^ 0xffffffff) >>> 0;
}
function dosTime(d) {
  const y = Math.max(1980, d.getFullYear());
  return {
    time: (d.getHours() << 11) | (d.getMinutes() << 5) | (d.getSeconds() >> 1),
    date: ((y - 1980) << 9) | ((d.getMonth() + 1) << 5) | d.getDate(),
  };
}

/** Écrit un zip : entries = [{ name (chemin avec /), abs (fichier source) }]. */
function writeZip(dest, entries) {
  if (entries.length > 0xfffe) throw new Error('Trop de fichiers pour un seul zip.');
  const fd = fs.openSync(dest, 'w');
  let pos = 0;
  const put = (b) => { fs.writeSync(fd, b); pos += b.length; };
  const central = [];
  try {
    for (const e of entries) {
      const data = fs.readFileSync(e.abs);
      if (data.length > 0xfffffffe) throw new Error(`Fichier trop gros pour un zip : ${e.abs}`);
      const name = Buffer.from(e.name, 'utf8');
      let body = zlib.deflateRawSync(data);
      let method = 8;
      if (body.length >= data.length) { body = data; method = 0; }
      const { time, date } = dosTime(fs.statSync(e.abs).mtime);
      const crc = crc32(data);
      const h = Buffer.alloc(30);
      h.writeUInt32LE(0x04034b50, 0); h.writeUInt16LE(20, 4); h.writeUInt16LE(0x0800, 6); h.writeUInt16LE(method, 8);
      h.writeUInt16LE(time, 10); h.writeUInt16LE(date, 12); h.writeUInt32LE(crc, 14);
      h.writeUInt32LE(body.length, 18); h.writeUInt32LE(data.length, 22); h.writeUInt16LE(name.length, 26);
      central.push({ name, method, time, date, crc, csize: body.length, size: data.length, offset: pos });
      put(h); put(name); put(body);
    }
    const start = pos;
    for (const c of central) {
      const h = Buffer.alloc(46);
      h.writeUInt32LE(0x02014b50, 0); h.writeUInt16LE(20, 4); h.writeUInt16LE(20, 6); h.writeUInt16LE(0x0800, 8);
      h.writeUInt16LE(c.method, 10); h.writeUInt16LE(c.time, 12); h.writeUInt16LE(c.date, 14); h.writeUInt32LE(c.crc, 16);
      h.writeUInt32LE(c.csize, 20); h.writeUInt32LE(c.size, 24); h.writeUInt16LE(c.name.length, 28);
      h.writeUInt32LE(c.offset, 42);
      put(h); put(c.name);
    }
    const end = Buffer.alloc(22);
    end.writeUInt32LE(0x06054b50, 0); end.writeUInt16LE(central.length, 8); end.writeUInt16LE(central.length, 10);
    end.writeUInt32LE(pos - start, 12); end.writeUInt32LE(start, 16);
    put(end);
  } finally {
    fs.closeSync(fd);
  }
}

/** Ouvre un zip : { entries: [{ name, dir }], read(entry) -> Buffer, close() }. */
function openZip(file) {
  const fd = fs.openSync(file, 'r');
  try {
    const size = fs.fstatSync(fd).size;
    const tailLen = Math.min(size, 22 + 0xffff);
    const tail = Buffer.alloc(tailLen);
    fs.readSync(fd, tail, 0, tailLen, size - tailLen);
    const at = tail.lastIndexOf(Buffer.from([0x50, 0x4b, 0x05, 0x06]));
    if (at < 0) throw new Error("Ce fichier n'est pas un zip valide.");
    const total = tail.readUInt16LE(at + 10);
    const cdSize = tail.readUInt32LE(at + 12);
    const cdOff = tail.readUInt32LE(at + 16);
    if (total === 0xffff || cdOff === 0xffffffff) throw new Error('Zip64 non géré.');
    const cd = Buffer.alloc(cdSize);
    fs.readSync(fd, cd, 0, cdSize, cdOff);
    const entries = [];
    let p = 0;
    for (let i = 0; i < total; i++) {
      if (cd.readUInt32LE(p) !== 0x02014b50) throw new Error('Zip abîmé.');
      const flags = cd.readUInt16LE(p + 8);
      const n = cd.readUInt16LE(p + 28), m = cd.readUInt16LE(p + 30), k = cd.readUInt16LE(p + 32);
      const name = cd.toString(flags & 0x800 ? 'utf8' : 'latin1', p + 46, p + 46 + n).replace(/\\/g, '/');
      entries.push({ name, dir: name.endsWith('/'), method: cd.readUInt16LE(p + 10), crc: cd.readUInt32LE(p + 16),
        csize: cd.readUInt32LE(p + 20), size: cd.readUInt32LE(p + 24), offset: cd.readUInt32LE(p + 42) });
      p += 46 + n + m + k;
    }
    return {
      entries,
      read(e) {
        const h = Buffer.alloc(30);
        fs.readSync(fd, h, 0, 30, e.offset);
        if (h.readUInt32LE(0) !== 0x04034b50) throw new Error('Zip abîmé.');
        const raw = Buffer.alloc(e.csize);
        fs.readSync(fd, raw, 0, e.csize, e.offset + 30 + h.readUInt16LE(26) + h.readUInt16LE(28));
        let data;
        if (e.method === 0) data = raw;
        else if (e.method === 8) data = zlib.inflateRawSync(raw);
        else throw new Error(`Compression non gérée (${e.method}).`);
        if (data.length !== e.size || crc32(data) !== e.crc) throw new Error(`Fichier abîmé dans le zip : ${e.name}`);
        return data;
      },
      close: () => fs.closeSync(fd),
    };
  } catch (err) {
    fs.closeSync(fd);
    throw err;
  }
}

// ---------- Outils ----------
const clean = (s) => String(s).replace(/[<>:"/\\|?*\x00-\x1f]/g, '_').replace(/[. ]+$/, '').trim() || '_';
const low = (s) => String(s).toLowerCase();
const posix = (p) => p.split(path.sep).join('/');

/** Segments d'un chemin venant d'un zip, ou null s'ils sortent du dossier voulu. */
function safeParts(rel) {
  const parts = rel.split('/').filter((p) => p !== '');
  if (!parts.length || parts.some((p) => p === '.' || p === '..' || /[:\x00]/.test(p))) return null;
  return parts;
}

function walkFiles(dir) {
  const out = [];
  const walk = (d, rel) => {
    let list;
    try { list = fs.readdirSync(d, { withFileTypes: true }); } catch { return; }
    for (const e of list) {
      if (e.isDirectory()) walk(path.join(d, e.name), [...rel, e.name]);
      else if (e.isFile()) out.push({ parts: [...rel, e.name], abs: path.join(d, e.name) });
    }
  };
  walk(dir, []);
  return out;
}

function readBytes(file, offset, length) {
  const fd = fs.openSync(file, 'r');
  try {
    const buf = Buffer.alloc(length);
    const n = fs.readSync(fd, buf, 0, length, offset);
    return buf.subarray(0, n);
  } finally {
    fs.closeSync(fd);
  }
}

const profName = (emu) => profileForExe(emu?.exe)?.name;

/** Dossier de données d'un émulateur (installation portable du launcher, sinon emplacement classique). */
function dataRoot(emu) {
  const exeDir = path.dirname(emu.exe);
  const spec = SPECS[profName(emu)];
  if (!spec) return exeDir;
  const list = [spec.root(exeDir), ...spec.standard()];
  return list.find((d) => fs.existsSync(d)) || list[0];
}

// ---------- Identifiants lus dans les ROMs ----------
/** Wii : identifiant à 6 caractères (ISO, WBFS, RVZ / WIA). */
function wiiGameId(file) {
  try {
    const ext = path.extname(file).toLowerCase();
    const offset = ext === '.wbfs' ? 0x200 : ext === '.rvz' || ext === '.wia' ? 0x58 : ext === '.iso' || ext === '.gcm' ? 0 : -1;
    if (offset < 0) return null;
    const id = readBytes(file, offset, 6).toString('latin1');
    return /^[A-Z0-9]{6}$/.test(id) ? id : null;
  } catch { return null; }
}

/** PSP : identifiant (ex. ULUS10041) lu dans UMD_DATA.BIN d'une ISO. */
function pspGameId(file) {
  try {
    if (path.extname(file).toLowerCase() !== '.iso') return null;
    const pvd = readBytes(file, 16 * 2048, 2048);
    if (pvd.toString('latin1', 1, 6) !== 'CD001') return null;
    const root = pvd.subarray(156, 190);
    const dir = readBytes(file, root.readUInt32LE(2) * 2048, Math.min(root.readUInt32LE(10), 1 << 20));
    let p = 0;
    while (p < dir.length) {
      const len = dir[p];
      if (!len) { p = (Math.floor(p / 2048) + 1) * 2048; continue; }
      const name = dir.toString('latin1', p + 33, p + 33 + dir[p + 32]).replace(/;\d+$/, '').toUpperCase();
      if (name === 'UMD_DATA.BIN') {
        const txt = readBytes(file, dir.readUInt32LE(p + 2) * 2048, 64).toString('latin1');
        const id = txt.split('|')[0].trim();
        return /^[A-Z]{4}\d{5}$/.test(id) ? id : null;
      }
      p += len;
    }
  } catch { /* pas une ISO PSP */ }
  return null;
}

/** 3DS : identifiant de titre sur 16 caractères hexadécimaux (.3ds / .cci / .cxi). */
function threeDsTitleId(file) {
  try {
    const h = readBytes(file, 0x100, 0x20);
    const magic = h.toString('latin1', 0, 4);
    const at = magic === 'NCSD' ? 8 : magic === 'NCCH' ? 0x18 : -1;
    if (at < 0) return null;
    return Buffer.from(h.subarray(at, at + 8)).reverse().toString('hex');
  } catch { return null; }
}

/** Wii U (jeu décompressé <jeu>/code/*.rpx) : identifiant de titre dans meta/meta.xml. */
function wiiuTitleId(file) {
  try {
    if (path.extname(file).toLowerCase() !== '.rpx') return null;
    const xml = fs.readFileSync(path.join(path.dirname(file), '..', 'meta', 'meta.xml'), 'utf8');
    return xml.match(/<title_id[^>]*>\s*([0-9a-fA-F]{16})\s*</)?.[1].toLowerCase() || null;
  } catch { return null; }
}

// ---------- Sauvegardes liées à l'identifiant du jeu ----------
// base(emu, game, write) -> { dir, accept(parts) } : le dossier de sauvegarde du jeu et ce qu'on y prend
const BY_ID = [
  { profile: 'Dolphin', system: 'wii',
    base: (emu, game) => {
      const id = wiiGameId(game.path);
      return id && { dir: path.join(dataRoot(emu), 'Wii', 'title', '00010000', Buffer.from(id.slice(0, 4)).toString('hex')), accept: () => true };
    } },
  { profile: 'PPSSPP', system: 'psp',
    base: (emu, game) => {
      const id = pspGameId(game.path);
      return id && { dir: path.join(dataRoot(emu), 'PSP', 'SAVEDATA'), accept: (parts) => parts.length > 1 && parts[0].toUpperCase().startsWith(id) };
    } },
  { profile: 'Azahar / Citra', system: '3ds',
    base: (emu, game, write) => {
      const id = threeDsTitleId(game.path);
      if (!id) return null;
      const tail = path.join('title', id.slice(0, 8), id.slice(8), '');
      const nand = path.join(dataRoot(emu), 'sdmc', 'Nintendo 3DS');
      let dir = null;
      try {
        for (const a of fs.readdirSync(nand)) for (const b of fs.readdirSync(path.join(nand, a))) {
          if (fs.existsSync(path.join(nand, a, b, tail))) dir = path.join(nand, a, b, tail);
        }
      } catch { /* pas encore de dossier 3DS */ }
      if (!dir && write) dir = path.join(nand, '0'.repeat(32), '0'.repeat(32), tail);
      return dir && { dir, accept: (parts) => parts.length > 1 && parts[0] === 'data' };
    } },
  { profile: 'Cemu', system: 'wiiu',
    base: (emu, game) => {
      const id = wiiuTitleId(game.path);
      return id && { dir: path.join(dataRoot(emu), 'mlc01', 'usr', 'save', id.slice(0, 8), id.slice(8)), accept: () => true };
    } },
];
const byIdFor = (emu, system) => BY_ID.find((h) => h.profile === profName(emu) && h.system === system);

// ---------- Cartes mémoire partagées ----------
const CARD_SPECS = [
  { profile: 'DuckStation', system: 'ps1', dir: (e) => path.join(dataRoot(e), 'memcards'), re: /\.(mcd|mcr|mc)$/i },
  { profile: 'PCSX2', system: 'ps2', dir: (e) => path.join(dataRoot(e), 'memcards'), re: /\.(ps2|mc2|mcd)$/i },
  { profile: 'Dolphin', system: 'gamecube', dir: (e) => path.join(dataRoot(e), 'GC'), re: /\.(raw|gcp)$/i },
  { profile: 'Flycast', system: 'dreamcast', dir: (e) => path.join(path.dirname(e.exe), 'data'), re: /^vmu_save.*\.bin$/i },
];
const cardsFor = (emu, system) => CARD_SPECS.find((c) => c.profile === profName(emu) && c.system === system);

// ---------- Sauvegardes liées au nom de la ROM ----------
/** Où une sauvegarde « <rom>.<ext> » est rangée pour cet émulateur. */
function nameDir(emu, game, isState) {
  const name = profName(emu);
  if (name && NAME_SYSTEMS_DIRS[name]) return path.join(dataRoot(emu), NAME_SYSTEMS_DIRS[name][isState ? 'state' : 'save']);
  if (name === 'Snes9x') return path.join(path.dirname(emu.exe), 'Saves');
  return path.dirname(game.path);
}

function nameSearchDirs(emus, game) {
  const dirs = [path.dirname(game.path)];
  for (const emu of emus) {
    const n = NAME_SYSTEMS_DIRS[profName(emu)];
    if (n) dirs.push(path.join(dataRoot(emu), n.save), path.join(dataRoot(emu), n.state));
    if (profName(emu) === 'Snes9x') dirs.push(path.join(path.dirname(emu.exe), 'Saves'));
  }
  return dirs;
}

const emusFor = (ctx, system) => ctx.emulators.filter((e) => e.exe && e.systems?.includes(system));
const pickEmu = (ctx, system) => {
  const list = emusFor(ctx, system);
  return list.find((e) => e.id === ctx.defaults?.[system]) || list[0];
};

// ---------- Export ----------
/**
 * Cherche les sauvegardes de toute la bibliothèque.
 * @param {{games: object[], emulators: object[], defaults?: object}} ctx
 * @returns {{ items: [{ name, abs, size }], games: number, consoles: number }}
 */
function collectSaves(ctx) {
  const items = [];
  const gamesWith = new Set();
  const consoles = new Set();
  const add = (system, folder, files) => {
    const seen = new Set();
    let n = 0;
    for (const f of files) {
      const key = low(f.parts.join('/'));
      if (seen.has(key)) continue;
      seen.add(key);
      const name = [ROOT, clean(byId[system]?.name || system), folder, ...f.parts.map(clean)].join('/');
      items.push({ name, abs: f.abs, size: fs.statSync(f.abs).size });
      n++;
    }
    if (n) consoles.add(system);
    return n;
  };

  const listCache = new Map();
  const listDir = (d) => {
    if (!listCache.has(d)) { try { listCache.set(d, fs.readdirSync(d)); } catch { listCache.set(d, []); } }
    return listCache.get(d);
  };

  const used = new Map(); // console -> noms de dossiers déjà pris
  for (const game of ctx.games) {
    if (!used.has(game.system)) used.set(game.system, new Set());
    const taken = used.get(game.system);
    let folder = clean(game.name);
    if (taken.has(low(folder))) folder = `${folder} [${clean(game.file || game.base)}]`;
    while (taken.has(low(folder))) folder += '_';
    taken.add(low(folder));

    const emus = emusFor(ctx, game.system);
    const files = [];
    const base = low(game.base);
    for (const dir of nameSearchDirs(emus, game)) {
      for (const f of listDir(dir)) {
        if (low(f).startsWith(base) && SUFFIX.test(f) && f.length - f.match(SUFFIX)[0].length === game.base.length) {
          files.push({ parts: [f], abs: path.join(dir, f) });
        }
      }
    }
    for (const emu of emus) {
      const h = byIdFor(emu, game.system);
      const b = h?.base(emu, game, false);
      if (!b || !fs.existsSync(b.dir)) continue;
      for (const f of walkFiles(b.dir)) if (b.accept(f.parts)) files.push(f);
    }
    if (add(game.system, folder, files)) gamesWith.add(game.path);
  }

  for (const system of new Set(ctx.games.map((g) => g.system))) {
    for (const emu of emusFor(ctx, system)) {
      const c = cardsFor(emu, system);
      if (!c) continue;
      add(system, CARDS, listDir(c.dir(emu)).filter((f) => c.re.test(f)).map((f) => ({ parts: [f], abs: path.join(c.dir(emu), f) })));
    }
  }
  return { items, games: gamesWith.size, consoles: consoles.size };
}

/** Écrit le zip (d'abord en .part, renommé à la fin). */
function writeExport(items, dest) {
  const part = `${dest}.part`;
  try {
    writeZip(part, items);
    fs.renameSync(part, dest);
  } catch (err) {
    fs.rmSync(part, { force: true });
    throw err;
  }
}

// ---------- Import ----------
const consoleOf = (label) => {
  const l = low(label).trim();
  return SYSTEMS.find((s) => l === s.id || l === low(s.name) || l === low(clean(s.name)) || s.aliases.includes(l))?.id || null;
};

function findGames(games, system, label) {
  const l = low(label);
  const hit = (g) => low(clean(g.name)) === l || low(clean(g.base)) === l || low(g.base) === l || low(g.name) === l;
  return games.filter((g) => (!system || g.system === system) && hit(g));
}

/** Écrit un fichier ; l'ancien, s'il est différent, est gardé à côté en « .bak-launcher ». */
function writeSafe(dest, data, stamp) {
  if (fs.existsSync(dest)) {
    if (fs.statSync(dest).size === data.length && fs.readFileSync(dest).equals(data)) return 'same';
    fs.copyFileSync(dest, `${dest}.${stamp}.bak-launcher`);
    fs.writeFileSync(dest, data);
    return 'replaced';
  }
  fs.mkdirSync(path.dirname(dest), { recursive: true });
  fs.writeFileSync(dest, data);
  return 'new';
}

/** Destination d'un fichier de sauvegarde d'un jeu -> { abs } | { error } */
function destFor(ctx, game, parts) {
  const emu = pickEmu(ctx, game.system);
  const m = parts.length === 1 && parts[0].match(SUFFIX);
  if (m) { // liée au nom : on la renomme d'après la ROM de la bibliothèque
    const dir = emu ? nameDir(emu, game, /\.state/i.test(m[0])) : path.dirname(game.path);
    return { abs: path.join(dir, game.base + m[0]) };
  }
  const h = emu && byIdFor(emu, game.system);
  const b = h?.base(emu, game, true);
  if (!b) return { error: h ? `identifiant de « ${game.name} » illisible dans la ROM` : `emplacement inconnu pour ${emu?.name || byId[game.system]?.name}` };
  if (!b.accept(parts)) return { error: 'ne correspond pas à ce jeu' };
  const abs = path.join(b.dir, ...parts);
  if (path.relative(b.dir, abs).startsWith('..')) return { error: 'chemin refusé' };
  return { abs };
}

function cardDest(ctx, system, name) {
  for (const emu of emusFor(ctx, system)) {
    const c = cardsFor(emu, system);
    if (c && c.re.test(name)) return { abs: path.join(c.dir(emu), name) };
  }
  return { error: 'aucune carte mémoire connue pour cette console' };
}

/**
 * Importe des fichiers : un zip d'export (Saves/<console>/<jeu>/…) ou des sauvegardes seules,
 * rangées dans le bon jeu d'après leur nom.
 * @returns {{ placed, replaced, same, skipped: [{ name, reason }] }}
 */
function importSaves(files, ctx) {
  const res = { placed: 0, replaced: 0, same: 0, skipped: [] };
  const stamp = new Date().toISOString().replace(/[:.]/g, '-');
  const put = (label, dest, data) => {
    if (dest.error) { res.skipped.push({ name: label, reason: dest.error }); return; }
    try {
      const r = writeSafe(dest.abs, data, stamp);
      if (r === 'new') res.placed++; else if (r === 'replaced') res.replaced++; else res.same++;
    } catch (err) {
      res.skipped.push({ name: label, reason: err.message });
    }
  };
  const loose = (label, fileName, getData) => {
    const m = fileName.match(SUFFIX);
    if (!m) { res.skipped.push({ name: label, reason: 'type de sauvegarde non reconnu' }); return; }
    const found = findGames(ctx.games, null, fileName.slice(0, -m[0].length));
    if (!found.length) { res.skipped.push({ name: label, reason: 'aucun jeu de ta bibliothèque ne porte ce nom' }); return; }
    if (found.length > 1) { res.skipped.push({ name: label, reason: `plusieurs jeux portent ce nom (${found.map((g) => byId[g.system].name).join(', ')})` }); return; }
    put(label, destFor(ctx, found[0], [fileName]), getData());
  };

  for (const file of files) {
    const isZip = /\.zip$/i.test(file) || readBytes(file, 0, 2).toString('latin1') === 'PK';
    if (!isZip) { loose(path.basename(file), path.basename(file), () => fs.readFileSync(file)); continue; }
    const zip = openZip(file);
    try {
      for (const e of zip.entries) {
        if (e.dir) continue;
        let parts = safeParts(e.name);
        if (!parts) { res.skipped.push({ name: e.name, reason: 'chemin refusé' }); continue; }
        if (low(parts[0]) === low(ROOT) && parts.length > 1) parts = parts.slice(1);
        const read = () => zip.read(e);
        try {
          if (parts.length === 1) { loose(e.name, parts[0], read); continue; }
          const system = consoleOf(parts[0]);
          if (!system) { res.skipped.push({ name: e.name, reason: `console « ${parts[0]} » inconnue` }); continue; }
          if (low(parts[1]) === low(CARDS) && parts.length === 3) { put(e.name, cardDest(ctx, system, parts[2]), read()); continue; }
          const found = findGames(ctx.games, system, parts[1]);
          if (!found.length) { res.skipped.push({ name: e.name, reason: `« ${parts[1]} » n'est pas dans ta bibliothèque` }); continue; }
          put(e.name, destFor(ctx, found[0], parts.slice(2)), read());
        } catch (err) {
          res.skipped.push({ name: e.name, reason: err.message });
        }
      }
    } finally {
      zip.close();
    }
  }
  return res;
}

module.exports = { collectSaves, writeExport, importSaves, writeZip, openZip, wiiGameId, pspGameId, threeDsTitleId, wiiuTitleId };

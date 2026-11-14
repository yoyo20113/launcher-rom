// Dossier de sauvegarde d'un jeu, pour l'émulateur qui le lance.
// Rien n'est écrit : on lit seulement les réglages de l'émulateur et l'en-tête de la ROM (identifiant du jeu).
//
// findSave(emu, rom) → { path, file, exact, reason? } ou { error }
//   path   dossier à ouvrir, ou fichier à montrer dans son dossier (file: true)
//   exact  true : la sauvegarde de ce jeu ; false : l'endroit le plus proche
//   reason 'nosave' (pas encore de sauvegarde : dossier où elle ira), 'shared' (carte mémoire commune
//          à tous les jeux), 'unknown' (jeu non identifié : dossier des sauvegardes de l'émulateur)
const fs = require('fs');
const os = require('os');
const path = require('path');
const crypto = require('crypto');
const { profileForExe } = require('./profiles');
const gamelists = require('./gamelists');

const appdata = () => process.env.APPDATA || path.join(os.homedir(), 'AppData', 'Roaming');
const docs = () => path.join(os.homedir(), 'Documents');
const exists = (p) => !!p && fs.existsSync(p);
const isDir = (p) => { try { return fs.statSync(p).isDirectory(); } catch { return false; } };
const ls = (d) => { try { return fs.readdirSync(d); } catch { return []; } };
const ext = (f) => path.extname(f).toLowerCase();
const stem = (f) => path.basename(f, path.extname(f));
const read = (file, pos, len) => {
  const fd = fs.openSync(file, 'r');
  try {
    const b = Buffer.alloc(len);
    return b.subarray(0, fs.readSync(fd, b, 0, len, pos));
  } finally { fs.closeSync(fd); }
};
const readText = (f) => { try { return fs.readFileSync(f, 'utf8'); } catch { return ''; } };
/** Valeur d'une clé `cle = valeur` (ini, cfg ; guillemets retirés), dans une section si demandée */
function iniValue(text, key, section) {
  let inSec = !section;
  for (const line of text.split(/\r?\n/)) {
    const s = line.match(/^\s*\[(.*)\]\s*$/);
    if (s) { inSec = !section || s[1].toLowerCase() === section.toLowerCase(); continue; }
    if (!inSec) continue;
    const m = line.match(/^\s*([^=]+?)\s*=\s*(.*?)\s*$/);
    if (m && m[1].toLowerCase() === key.toLowerCase()) return m[2].replace(/^"(.*)"$/, '$1');
  }
  return undefined;
}
const under = (base, rel) => (rel && path.isAbsolute(rel) ? rel : path.join(base, rel || ''));

// Résultats
const found = (p, file = isDir(p) === false) => ({ path: p, file, exact: true });
const shared = (p) => (exists(p) ? { path: p, file: !isDir(p), exact: false, reason: 'shared' } : null);
/** Pas (encore) de sauvegarde : l'endroit existant le plus proche de celui où elle ira, sans remonter au-dessus de `root` */
function nearest(expected, root, reason = 'nosave') {
  let p = expected;
  const r = path.resolve(root).toLowerCase();
  while (p && !exists(p)) {
    const up = path.dirname(p);
    if (up === p || !path.resolve(up).toLowerCase().startsWith(r)) return null;
    p = up;
  }
  return p ? { path: p, file: !isDir(p), exact: false, reason } : null;
}
/** Fichier de sauvegarde au nom de la ROM dans `dir` (Pokémon.sav, Pokémon.srm…) */
function sameNameIn(dir, rom, exts = ['.sav', '.srm', '.dsv', '.sav1']) {
  const want = stem(rom).toLowerCase();
  const f = ls(dir).find((n) => n.toLowerCase().startsWith(want + '.') && exts.includes(ext(n)));
  return f ? path.join(dir, f) : null;
}

// ---------- Identifiant du jeu, lu dans la ROM ----------

/** Wii U : identifiant du titre (16 hex, minuscules) */
function wiiuTitleId(rom) {
  const e = ext(rom);
  if (e === '.rpx') {
    const title = path.dirname(path.dirname(rom)); // …/Jeu/code/jeu.rpx
    for (const f of [path.join(title, 'meta', 'meta.xml'), path.join(title, 'code', 'app.xml')]) {
      const m = readText(f).match(/<title_id[^>]*>\s*([0-9a-f]{16})\s*</i);
      if (m) return m[1].toLowerCase();
    }
    return null;
  }
  if (e === '.wua') { // archive Cemu : les dossiers s'appellent <titre>_v<version>, table des noms en fin de fichier
    const size = fs.statSync(rom).size;
    const len = Math.min(size, 8 * 1024 * 1024);
    const ids = [...read(rom, size - len, len).toString('latin1').matchAll(/(0005000[0-9a-f])([0-9a-f]{8})_v\d+/gi)];
    const game = ids.find((m) => m[1].toLowerCase() === '00050000') || ids[0]; // le jeu, pas sa mise à jour / ses DLC
    return game ? ('00050000' + game[2]).toLowerCase() : null;
  }
  return null;
}

/** 3DS : identifiant du titre (16 hex, minuscules) — en-tête NCSD (.3ds/.cci) ou NCCH (.cxi), jamais chiffré */
function ctrTitleId(rom) {
  const h = read(rom, 0x100, 0x20);
  const magic = h.toString('latin1', 0, 4);
  const at = magic === 'NCSD' ? 0x08 : magic === 'NCCH' ? 0x18 : -1;
  if (at < 0 || h.length < at + 8) return null;
  return h.readBigUInt64LE(at).toString(16).padStart(16, '0');
}

/** GameCube / Wii : identifiant à 6 caractères (ex. GALE01) */
function discGameId(rom) {
  const e = ext(rom);
  const at = { '.iso': 0, '.gcm': 0, '.wbfs': 0x200, '.ciso': 0x8000, '.rvz': 0x58, '.wia': 0x58 }[e];
  if (at === undefined) return null;
  const id = read(rom, at, 6).toString('latin1');
  if (!/^[A-Z0-9]{6}$/.test(id)) return null;
  const isWii = read(rom, at + 0x18, 4).readUInt32BE(0) === 0x5d1c9ea3;
  return { id, wii: isWii };
}

/** ISO 9660 : contenu d'un fichier à la racine (petits fichiers) */
function isoRootFile(rom, name) {
  const pvd = read(rom, 16 * 2048, 2048);
  if (pvd.toString('latin1', 1, 6) !== 'CD001') return null;
  const lba = pvd.readUInt32LE(156 + 2), size = pvd.readUInt32LE(156 + 10);
  const dir = read(rom, lba * 2048, Math.min(size, 64 * 1024));
  for (let i = 0; i < dir.length;) {
    const len = dir[i];
    if (!len) { i = (Math.floor(i / 2048) + 1) * 2048; continue; }
    const n = dir.toString('latin1', i + 33, i + 33 + dir[i + 32]).replace(/;1$/, '');
    if (n.toUpperCase() === name) return read(rom, dir.readUInt32LE(i + 2) * 2048, Math.min(dir.readUInt32LE(i + 10), 4096));
    i += len;
  }
  return null;
}
/** PSP : identifiant du jeu (ex. ULUS10041) */
function pspGameId(rom) {
  if (ext(rom) !== '.iso') return null;
  const m = isoRootFile(rom, 'UMD_DATA.BIN')?.toString('latin1').match(/^([A-Z]{4})-?(\d{5})/);
  return m ? m[1] + m[2] : null;
}

// Switch : l'identifiant est dans le nom du fichier ([0100…]), sinon dans le nom du ticket (.nsp),
// sinon dans l'en-tête des NCA (chiffré avec la clé header_key de prod.keys, celle de l'émulateur).
const baseId = (id) => (BigInt('0x' + id) & ~0x1fffn).toString(16).toUpperCase().padStart(16, '0');
function hfsEntries(file, at) {
  const h = read(file, at, 16);
  const magic = h.toString('latin1', 0, 4);
  if (magic !== 'PFS0' && magic !== 'HFS0') return [];
  const n = h.readUInt32LE(4), strSize = h.readUInt32LE(8), esz = magic === 'PFS0' ? 0x18 : 0x40;
  if (n > 4096) return [];
  const t = read(file, at + 16, n * esz + strSize);
  const data = at + 16 + n * esz + strSize;
  return Array.from({ length: n }, (_, i) => {
    const e = i * esz;
    const no = n * esz + t.readUInt32LE(e + 16);
    return { name: t.toString('utf8', no, t.indexOf(0, no)), offset: data + Number(t.readBigUInt64LE(e)) };
  });
}
function ncaProgramId(file, at, headerKey) {
  const iv = Buffer.alloc(16);
  iv.writeUInt32BE(1, 12); // secteur 1 (0x200-0x400), numéroté en gros-boutiste
  const d = crypto.createDecipheriv('aes-128-xts', headerKey, iv);
  const sec = Buffer.concat([d.update(read(file, at + 0x200, 0x200)), d.final()]);
  if (!/^NCA[0-3]$/.test(sec.toString('latin1', 0, 4))) return null;
  return sec.readBigUInt64LE(0x10).toString(16).toUpperCase().padStart(16, '0');
}
/** Identifiants possibles du jeu (16 hex, majuscules), du plus probable au moins probable */
function switchTitleIds(rom, keysFile) {
  const fromName = path.basename(rom).match(/\b(01[0-9a-f]{14})\b/i);
  if (fromName) return [baseId(fromName[1])];
  const e = ext(rom);
  let files = [];
  try {
    if (e === '.nsp' || e === '.nsz') files = hfsEntries(rom, 0);
    else if (e === '.xci' || e === '.xcz') {
      const root = hfsEntries(rom, Number(read(rom, 0x130, 8).readBigUInt64LE(0)));
      const secure = root.find((p) => p.name === 'secure');
      if (secure) files = hfsEntries(rom, secure.offset);
    }
  } catch { return []; }
  const count = new Map();
  const add = (id) => count.set(baseId(id), (count.get(baseId(id)) || 0) + 1);
  for (const f of files) {
    const m = f.name.match(/^(01[0-9a-f]{14})[0-9a-f]{16}\.tik$/i);
    if (m) add(m[1]);
  }
  const hk = keysFile && readText(keysFile).match(/^\s*header_key\s*=\s*([0-9a-f]{64})\s*$/im);
  if (hk) {
    for (const f of files.filter((x) => /\.nca$/i.test(x.name)).slice(0, 16)) {
      try { const id = ncaProgramId(rom, f.offset, Buffer.from(hk[1], 'hex')); if (id) add(id); } catch {}
    }
  }
  return [...count].sort((a, b) => b[1] - a[1]).map(([id]) => id);
}

// ---------- Émulateurs ----------
const portableDir = (emu, name) => (isDir(path.join(path.dirname(emu.exe), name)) ? path.join(path.dirname(emu.exe), name) : null);
/** Dossier de données d'après le fichier de réglages (gamelists sait lequel est utilisé) */
const settingsDir = (emu, up = 0) => {
  let f = gamelists.settingsFile(emu);
  for (let i = 0; f && i <= up; i++) f = path.dirname(f);
  return f;
};

/** Dossier de données (« user ») des émulateurs Switch / 3DS : sert aux sauvegardes et aux dossiers de mods. */
function yuzuData(emu) {
  const cfg = gamelists.settingsFile(emu);
  return { cfg, data: cfg ? path.dirname(path.dirname(cfg)) : portableDir(emu, 'user') || path.join(appdata(), stem(emu.exe)) };
}
const ryujinxData = (emu) => portableDir(emu, 'portable') || path.join(appdata(), 'Ryujinx');
function azaharData(emu) {
  const cfg = gamelists.settingsFile(emu);
  return { cfg, data: cfg ? path.dirname(path.dirname(cfg)) : portableDir(emu, 'user')
    || ['Azahar', 'Citra', 'Lime3DS'].map((n) => path.join(appdata(), n)).find(isDir) || path.join(appdata(), 'Azahar') };
}

const FINDERS = {
  Cemu(emu, rom) {
    const s = gamelists.settingsFile(emu);
    const data = s ? path.dirname(s) : portableDir(emu, 'portable') || path.join(appdata(), 'Cemu');
    const custom = readText(s).match(/<mlc_path>\s*([^<]+?)\s*<\/mlc_path>/)?.[1];
    const saves = path.join(custom || path.join(data, 'mlc01'), 'usr', 'save');
    const id = wiiuTitleId(rom);
    if (!id) return nearest(saves, data, 'unknown');
    const dir = path.join(saves, id.slice(0, 8), id.slice(8));
    return exists(path.join(dir, 'user')) ? found(path.join(dir, 'user')) : nearest(dir, data);
  },

  'Yuzu (fork)'(emu, rom) {
    const { cfg, data } = yuzuData(emu);
    const text = readText(cfg);
    const custom = /^nand_directory\\default\s*=\s*false/m.test(text) && iniValue(text, 'nand_directory');
    const nand = custom || path.join(data, 'nand');
    const saves = path.join(nand, 'user', 'save', '0000000000000000');
    const ids = switchTitleIds(rom, path.join(data, 'keys', 'prod.keys'));
    if (!ids.length) return nearest(saves, data, 'unknown');
    const users = ls(saves).filter((u) => /^[0-9a-f]{32}$/i.test(u));
    for (const id of ids) {
      for (const u of users) {
        const t = ls(path.join(saves, u)).find((n) => n.toUpperCase() === id);
        if (t) return found(path.join(saves, u, t));
      }
    }
    return nearest(users.length === 1 ? path.join(saves, users[0]) : saves, data);
  },

  Ryujinx(emu) {
    const data = ryujinxData(emu);
    return nearest(path.join(data, 'bis', 'user', 'save'), data, 'unknown');
  },

  'Azahar / Citra'(emu, rom) {
    const { cfg, data } = azaharData(emu);
    const text = readText(cfg);
    const custom = /^use_custom_storage\s*=\s*true/m.test(text) && iniValue(text, 'sdmc_directory');
    const titles = path.join(custom || path.join(data, 'sdmc'), 'Nintendo 3DS', '0'.repeat(32), '0'.repeat(32), 'title');
    let id = null;
    try { id = ctrTitleId(rom); } catch {}
    if (!id) return nearest(titles, data, 'unknown');
    const dir = path.join(titles, id.slice(0, 8), id.slice(8), 'data');
    return exists(dir) ? found(dir) : nearest(dir, data);
  },

  Dolphin(emu, rom) {
    const d = path.dirname(emu.exe);
    const user = exists(path.join(d, 'portable.txt')) ? path.join(d, 'User')
      : [path.join(appdata(), 'Dolphin Emulator'), path.join(docs(), 'Dolphin Emulator')].find(isDir) || path.join(d, 'User');
    let g = null;
    try { g = discGameId(rom); } catch {}
    if (!g) return nearest(path.join(user, 'GC'), user, 'unknown');
    if (g.wii) {
      const dir = path.join(user, 'Wii', 'title', '00010000', Buffer.from(g.id.slice(0, 4), 'latin1').toString('hex'), 'data');
      return exists(dir) ? found(dir) : nearest(dir, user);
    }
    const region = { E: 'USA', J: 'JAP', K: 'KOR' }[g.id[3]] || 'EUR';
    const card = path.join(user, 'GC', region, 'Card A');
    const gci = ls(card).find((n) => n.toUpperCase().startsWith(`${g.id.slice(4)}-${g.id.slice(0, 4)}-`));
    if (gci) return found(path.join(card, gci), true);
    return shared(path.join(user, 'GC', `MemoryCardA.${region}.raw`)) || nearest(card, user);
  },

  PCSX2(emu) {
    const d = path.dirname(emu.exe);
    const data = exists(path.join(d, 'portable.ini')) || exists(path.join(d, 'portable.txt')) ? d : path.join(docs(), 'PCSX2');
    const ini = readText(path.join(data, 'inis', 'PCSX2.ini'));
    const cards = under(data, iniValue(ini, 'MemoryCards', 'Folders') || 'memcards');
    const slot1 = path.join(cards, iniValue(ini, 'Slot1_Filename', 'MemoryCards') || 'Mcd001.ps2');
    return shared(slot1) || nearest(cards, data);
  },

  DuckStation(emu, rom) {
    const s = gamelists.settingsFile(emu);
    const data = s ? path.dirname(s) : path.dirname(emu.exe);
    const cards = under(data, iniValue(readText(s), 'Directory', 'MemoryCards') || 'memcards');
    // Carte par jeu (réglage par défaut) : « <Titre du jeu>_1.mcd » ; on compare les mots du nom
    const words = (t) => new Set(t.toLowerCase().normalize('NFD').replace(/[̀-ͯ]/g, '').split(/[^a-z0-9]+/).filter((w) => w.length > 1));
    const want = words(stem(rom).replace(/\(.*?\)|\[.*?\]/g, ''));
    let best = null, score = 0;
    for (const f of ls(cards).filter((n) => ext(n) === '.mcd' && !/^shared_card/i.test(n))) {
      const have = words(stem(f).replace(/_\d+$/, ''));
      const common = [...want].filter((w) => have.has(w)).length;
      const sc = common / Math.max(want.size, have.size, 1);
      if (sc > score) { best = f; score = sc; }
    }
    if (best && score >= 0.5) return found(path.join(cards, best), true);
    return nearest(cards, data);
  },

  PPSSPP(emu, rom) {
    const d = path.dirname(emu.exe);
    const stick = !exists(path.join(d, 'installed.txt')) && isDir(path.join(d, 'memstick')) ? path.join(d, 'memstick') : path.join(docs(), 'PPSSPP');
    const saves = path.join(stick, 'PSP', 'SAVEDATA');
    let id = null;
    try { id = pspGameId(rom); } catch {}
    if (!id) return nearest(saves, stick, 'unknown');
    const mine = ls(saves).filter((n) => n.toUpperCase().startsWith(id));
    if (mine.length === 1) return found(path.join(saves, mine[0]));
    if (mine.length) return found(path.join(saves, mine[0]), true); // plusieurs : montrés dans SAVEDATA
    return nearest(saves, stick);
  },

  Flycast(emu, rom) {
    const s = gamelists.settingsFile(emu);
    const data = path.join(s ? path.dirname(s) : path.dirname(emu.exe), 'data');
    const own = ls(data).find((n) => n.toLowerCase().startsWith(stem(rom).toLowerCase()) && ext(n) === '.bin');
    if (own) return found(path.join(data, own), true);
    return shared(path.join(data, 'vmu_save_A1.bin')) || nearest(data, path.dirname(data));
  },

  RetroArch(emu, rom) {
    const d = path.dirname(emu.exe);
    const cfg = readText([path.join(d, 'retroarch.cfg'), path.join(appdata(), 'RetroArch', 'retroarch.cfg')].find(exists));
    const dirOf = (v, fallback) => (!v || v === 'default' ? fallback : v.startsWith(':') ? path.join(d, v.slice(1).replace(/^[\\/]/, '')) : v);
    const romDir = path.dirname(rom);
    const inContent = iniValue(cfg, 'savefiles_in_content_dir') === 'true';
    const saves = inContent ? romDir : dirOf(iniValue(cfg, 'savefile_directory'), romDir);
    // Sous-dossier par cœur (« mGBA ») ou par dossier de la ROM, selon les réglages : on regarde partout
    const dirs = [saves, ...ls(saves).map((n) => path.join(saves, n)).filter(isDir)];
    for (const dir of dirs) {
      const f = sameNameIn(dir, rom);
      if (f) return found(f, true);
    }
    const core = (emu.args || '').match(/cores[\\/]+([\w-]+)_libretro\.dll/i)?.[1];
    const coreName = core && iniValue(readText(path.join(d, 'info', `${core}_libretro.info`)), 'corename');
    const sub = !inContent && iniValue(cfg, 'sort_savefiles_enable') === 'true' && coreName ? path.join(saves, coreName) : saves;
    return nearest(sub, saves === romDir ? romDir : d);
  },

  melonDS(emu, rom) {
    const d = path.dirname(emu.exe);
    const cfg = readText([path.join(d, 'melonDS.toml'), path.join(d, 'melonDS.ini'), path.join(appdata(), 'melonDS', 'melonDS.toml'), path.join(appdata(), 'melonDS', 'melonDS.ini')].find(exists));
    const dir = cfg.match(/^\s*SaveFilePath\s*=\s*"?([^"\r\n]*)"?/m)?.[1] || path.dirname(rom);
    const f = sameNameIn(dir, rom);
    return f ? found(f, true) : nearest(dir, dir);
  },
};

/**
 * Où sont les sauvegardes de ce jeu dans cet émulateur ?
 * @returns {{ path, file, exact, reason? } | { error }}
 */
function findSave(emu, rom) {
  const name = profileForExe(emu?.exe)?.name;
  const finder = FINDERS[name];
  let r = null;
  try {
    if (finder) r = finder(emu, rom);
    else { // émulateur inconnu : sauvegarde au nom de la ROM, à côté d'elle
      const f = sameNameIn(path.dirname(rom), rom);
      r = f ? found(f, true) : null;
    }
  } catch (err) {
    return { error: `Impossible de trouver les sauvegardes : ${err.message}` };
  }
  if (r) return r;
  return { error: finder
    ? `${emu.name} n'a encore rien sauvegardé : lance le jeu une première fois et sauvegarde.`
    : `Je ne sais pas où ${emu.name} range ses sauvegardes.` };
}

module.exports = { yuzuData, ryujinxData, azaharData, findSave, wiiuTitleId, ctrTitleId, discGameId, pspGameId, switchTitleIds, FINDERS };

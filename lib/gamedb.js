// Base des jeux connus, par console : les listes officielles No-Intro (cartouches) et Redump (disques),
// celles qu'utilise RetroArch (libretro-database). Elles donnent, pour chaque jeu, son nom officiel
// (« Legend of Zelda, The - A Link to the Past (France) »), son CRC32 et son numéro de série.
//
// Téléchargées au premier besoin puis gardées 30 jours dans le cache (hors ligne : la vieille liste sert).
// Switch : pas de liste publique exploitable, on se sert des id de titre de la base de jaquettes.
//
//   gamedb.ensure(console)        télécharge la liste si besoin (asynchrone)
//   gamedb.get(console)           liste déjà en cache, ou null (synchrone, pour le scan)
//   db.byCrc / bySerial / bySha1 / byId   -> nom officiel
//   db.matchName(noms, régions)   -> { title, how } : clé exacte (how 'exact') ou approchée
//   db.search(texte)              -> noms officiels (fenêtre « Ce n'est pas le bon jeu ? »)
const fs = require('fs');
const path = require('path');
const { titleKey, createTitleIndex } = require('./titlematch');

const RAW = 'https://raw.githubusercontent.com/libretro/libretro-database/master';
const DAY = 24 * 3600 * 1000;
const TTL = 30 * DAY;
const RETRY = 3600 * 1000; // échec de téléchargement : on réessaie au bout d'une heure
const VERSION = 2;
const UA = { 'User-Agent': 'launcher-rom' };

const NI = (n) => `metadat/no-intro/${n}.dat`;
const RD = (n) => `metadat/redump/${n}.dat`;
const SOURCES = {
  nes: [NI('Nintendo - Nintendo Entertainment System')],
  snes: [NI('Nintendo - Super Nintendo Entertainment System')],
  n64: [NI('Nintendo - Nintendo 64')],
  gb: [NI('Nintendo - Game Boy')],
  gbc: [NI('Nintendo - Game Boy Color')],
  gba: [NI('Nintendo - Game Boy Advance')],
  nds: [NI('Nintendo - Nintendo DS')],
  '3ds': [NI('Nintendo - Nintendo 3DS')],
  megadrive: [NI('Sega - Mega Drive - Genesis')],
  mastersystem: [NI('Sega - Master System - Mark III')],
  gamegear: [NI('Sega - Game Gear')],
  gamecube: [RD('Nintendo - GameCube')],
  wii: [RD('Nintendo - Wii')],
  wiiu: ['dat/Nintendo - Wii U.dat'],
  ps1: [RD('Sony - PlayStation')],
  ps2: [RD('Sony - PlayStation 2')],
  psp: [RD('Sony - PlayStation Portable'), NI('Sony - PlayStation Portable')],
  dreamcast: [RD('Sega - Dreamcast')],
  arcade: ['metadat/fbneo-split/FBNeo - Arcade Games.dat'],
};
// Empreinte SHA-1 gardée seulement là où un .chd la donne directement (DVD)
const WITH_SHA1 = new Set(['ps2', 'psp']);

// Versions à ne pas proposer par le nom (elles restent reconnues par leur empreinte)
const JUNK = /\((?:[^)]*\b(?:beta|proto|prototype|demo|sample|kiosk|pirate|hack|debug|preview|promo|trial|program|test|conversion|aftermarket|homebrew|translation|alt)\b[^)]*)\)/i;
// Régions préférées quand plusieurs versions portent le même titre
const DEFAULT_REGIONS = ['france', 'europe', 'world', 'usa', 'canada', 'uk', 'australia', 'japan'];
// Dernière lettre d'un code de jeu Nintendo (GALE, IRBF, NSME…) -> région
const CODE_REGIONS = { E: 'usa', P: 'europe', F: 'france', D: 'germany', S: 'spain', I: 'italy', J: 'japan', K: 'korea', U: 'australia', X: 'europe', Y: 'europe', Z: 'europe', A: 'world', W: 'world' };
const SHORT_REGIONS = { fr: 'france', eu: 'europe', eur: 'europe', pal: 'europe', us: 'usa', usa: 'usa', jp: 'japan', jpn: 'japan', u: 'usa', e: 'europe', f: 'france', j: 'japan' };

/** Numéro de série tel qu'il est indexé (et tel que romid le lit). */
function normSerial(system, s) {
  const v = String(s || '').trim().toUpperCase();
  if (!v) return null;
  if (system === 'gamecube' || system === 'wii' || system === 'wiiu') {
    if (/^[A-Z0-9]{4}$/.test(v)) return v;
    if (/^[A-Z0-9]{6}$/.test(v)) return v.slice(0, 4); // ALZP01 (dat/)
    return v.split('-').find((p) => /^[A-Z0-9]{4}$/.test(p)) || null; // DL-DOL-GALE-USA, RVL-RMCP-EUR
  }
  if (system === 'dreamcast') return v.replace(/[^A-Z0-9]/g, '') || null;
  return v;
}

/** Lit un fichier .dat (format clrmamepro) : [{ name, serials, crcs, sha1s, short }]. */
function parseDat(text) {
  const out = [];
  for (const block of String(text).split(/^game \(/m).slice(1)) {
    const name = block.match(/^\s*name "((?:[^"\\]|\\.)*)"/m)?.[1]?.replace(/\\"/g, '"');
    if (!name || !name.trim() || /^\s*\(/.test(name)) continue;
    const serials = [...block.matchAll(/\bserial "([^"]+)"/g)].flatMap((m) => m[1].split(/\s*,\s*/)).filter(Boolean);
    const crcs = [...block.matchAll(/\bcrc ([0-9A-Fa-f]{8})\b/g)].map((m) => m[1].toUpperCase());
    const sha1s = [...block.matchAll(/\bsha1 ([0-9A-Fa-f]{40})\b/g)].map((m) => m[1].toUpperCase());
    const short = block.match(/\brom \( name "?([^"\s]+?)\.zip"?\s/)?.[1]?.toLowerCase() || null;
    out.push({ name: name.trim(), serials: [...new Set(serials)], crcs: [...new Set(crcs)], sha1s: [...new Set(sha1s)], short });
  }
  return out;
}

/** Index compact d'une console à partir des entrées de ses listes. */
function buildIndex(system, entries) {
  const titles = [];
  const at = new Map();
  const crc = {};
  const serial = {};
  const sha1 = {};
  const short = {};
  for (const e of entries) {
    if (!at.has(e.name)) { at.set(e.name, titles.length); titles.push(e.name); }
    const i = at.get(e.name);
    if (system !== 'arcade') for (const c of e.crcs) if (!(c in crc)) crc[c] = i;
    // Un même code peut désigner plusieurs versions (GALE : USA et Corée, révisions) : on les garde toutes
    for (const s of e.serials) {
      const k = normSerial(system, s);
      if (!k) continue;
      const list = (serial[k] ||= []);
      if (!list.includes(i)) list.push(i);
    }
    if (WITH_SHA1.has(system)) for (const h of e.sha1s) if (!(h in sha1)) sha1[h] = i;
    if (system === 'arcade' && e.short && !(e.short in short)) short[e.short] = i;
  }
  return { v: VERSION, system, titles, crc, serial, sha1, short };
}

/** Régions d'un nom : « (France) », « (USA, Europe) », « (Fr) »… */
function regionsOf(name) {
  const out = [];
  for (const m of String(name).matchAll(/\(([^)]*)\)/g)) {
    for (const part of m[1].toLowerCase().split(/\s*,\s*/)) {
      const r = SHORT_REGIONS[part] || part;
      if (DEFAULT_REGIONS.includes(r) || ['germany', 'spain', 'italy', 'korea', 'brazil', 'asia'].includes(r)) out.push(r);
    }
  }
  return out;
}

/** Ajoute les fonctions de recherche à un index chargé. */
function wrap(raw) {
  const { titles } = raw;
  let index = null;
  let byKey = null;
  let junkIndex = null;
  const titleAt = (i) => (i == null ? null : titles[i]);

  const names = () => {
    if (index) return;
    byKey = new Map();
    // Les versions « propres » d'abord : un titre de démo ne sert que s'il n'y a rien d'autre
    const order = [...titles.keys()].sort((a, b) => (JUNK.test(titles[a]) ? 1 : 0) - (JUNK.test(titles[b]) ? 1 : 0));
    for (const i of order) {
      const k = titleKey(titles[i]);
      if (!k) continue;
      if (!byKey.has(k)) byKey.set(k, []);
      byKey.get(k).push(titles[i]);
    }
    // Recherche approchée : seulement parmi les titres qui ont une version « propre »
    const entries = [...byKey.entries()].map(([key, list]) => ({ key, label: list[0], value: key }));
    index = createTitleIndex(entries.filter((e) => !JUNK.test(byKey.get(e.key)[0])));
    junkIndex = createTitleIndex(entries.filter((e) => JUNK.test(byKey.get(e.key)[0])));
  };

  /** Version à garder parmi celles qui portent le même titre : la région voulue, pas une démo, la plus courte. */
  const pick = (list, wanted = []) => {
    const want = [...wanted, ...DEFAULT_REGIONS];
    const rank = (n) => {
      const r = regionsOf(n);
      const i = want.findIndex((w) => r.includes(w));
      return [JUNK.test(n) ? 1 : 0, i < 0 ? want.length : i, /\((?:rev|v\d)/i.test(n) ? 1 : 0, n.length];
    };
    return [...list].sort((a, b) => {
      const x = rank(a); const y = rank(b);
      for (let i = 0; i < x.length; i++) if (x[i] !== y[i]) return x[i] - y[i];
      return 0;
    })[0];
  };

  return {
    system: raw.system,
    size: titles.length,
    byCrc: (c) => titleAt(c && raw.crc[String(c).toUpperCase()]),
    bySerial(s) {
      const k = normSerial(raw.system, s);
      const list = (k && raw.serial[k]) || [];
      if (list.length < 2) return titleAt(list[0]);
      const region = /^[A-Z0-9]{4}$/.test(k) ? CODE_REGIONS[k[3]] : /^CTR-[A-Z]-[A-Z0-9]{4}$/.test(k) ? CODE_REGIONS[k.at(-1)] : null;
      return pick(list.map(titleAt), region ? [region] : []);
    },
    bySha1: (h) => titleAt(h && raw.sha1?.[String(h).toUpperCase()]),
    byShort: (s) => titleAt(s && raw.short?.[String(s).toLowerCase()]),
    byId: (id) => titleAt(id && raw.ids?.[id]),
    has: (title) => titles.includes(title),

    /** Titre officiel d'après des noms (nom de fichier, titre lu dans la ROM…). approx = false : clé exacte seulement. */
    matchName(list, { regions = [], approx = true } = {}) {
      names();
      const names_ = [].concat(list).filter(Boolean);
      // Clé exacte : tous les titres (même une démo) ; approchée : seulement les vrais jeux
      const hit = index.exact(names_) || junkIndex.exact(names_) || (approx ? index.match(names_) : null);
      if (!hit) return null;
      const wanted = [...regions, ...names_.flatMap(regionsOf)];
      return { title: pick(byKey.get(hit.key), wanted), how: hit.how };
    },

    /** Autres versions d'un titre (même titre, autre région). */
    variants(title) {
      names();
      return byKey.get(titleKey(title)) || [];
    },

    /** Titres officiels qui correspondent à une recherche (une version par titre). */
    search(query, limit = 40) {
      names();
      const found = index.search(query, limit);
      if (found.length < limit) found.push(...junkIndex.search(query, limit - found.length));
      return found.map((r) => pick(byKey.get(r.key)));
    },
  };
}

function createGameDb({ cacheDir, coverDb = null, fetchImpl = fetch, now = Date.now }) {
  const dir = path.join(cacheDir, 'gamedb');
  const mem = new Map(); // console -> base enveloppée
  const failed = new Map(); // console -> date du dernier échec
  const pending = new Map();

  const fileOf = (system) => path.join(dir, `${system}.json`);
  const readRaw = (system) => {
    try {
      const raw = JSON.parse(fs.readFileSync(fileOf(system), 'utf8'));
      return raw.v === VERSION ? raw : null;
    } catch {
      return null;
    }
  };

  // Switch : id de titre -> nom, d'après la base de jaquettes (« Nom [0100…].jpg »)
  function switchDb() {
    const ids = coverDb?.idTitles?.('switch') || {};
    const titles = [];
    const map = {};
    for (const [id, name] of Object.entries(ids)) { map[id] = titles.length; titles.push(name); }
    return titles.length ? wrap({ v: VERSION, system: 'switch', titles, crc: {}, serial: {}, sha1: {}, short: {}, ids: map }) : null;
  }

  function get(system) {
    if (mem.has(system)) return mem.get(system);
    if (system === 'switch') {
      const db = switchDb();
      if (db) mem.set(system, db);
      return db;
    }
    if (!SOURCES[system]) return null;
    const raw = readRaw(system);
    if (!raw) return null;
    const db = wrap(raw);
    db.at = raw.at;
    mem.set(system, db);
    return db;
  }

  async function download(system) {
    const entries = [];
    for (const src of SOURCES[system]) {
      const r = await fetchImpl(`${RAW}/${src.split('/').map(encodeURIComponent).join('/')}`, { headers: UA });
      if (!r.ok) throw new Error(`${r.status} sur GitHub`);
      entries.push(...parseDat(await r.text()));
    }
    if (!entries.length) throw new Error('Liste vide');
    const raw = { ...buildIndex(system, entries), at: now() };
    fs.mkdirSync(dir, { recursive: true });
    fs.writeFileSync(`${fileOf(system)}.part`, JSON.stringify(raw));
    fs.renameSync(`${fileOf(system)}.part`, fileOf(system));
    const db = wrap(raw);
    db.at = raw.at;
    mem.set(system, db);
    return db;
  }

  return {
    supports: (system) => !!SOURCES[system] || system === 'switch',
    get,

    /** Liste à télécharger ou trop vieille ? (un échec récent n'est pas retenté tout de suite) */
    stale(system) {
      if (!SOURCES[system]) return false;
      if (now() - (failed.get(system) || 0) < RETRY) return false;
      const db = get(system);
      return !db || now() - (db.at || 0) > TTL;
    },

    /** Télécharge la liste d'une console si elle manque ou date de plus de 30 jours. Hors ligne : la vieille sert. */
    async ensure(system) {
      if (!this.stale(system)) return get(system);
      if (!pending.has(system)) {
        pending.set(system, download(system)
          .catch(() => { failed.set(system, now()); return get(system); })
          .finally(() => pending.delete(system)));
      }
      return pending.get(system);
    },
  };
}

module.exports = { createGameDb, parseDat, buildIndex, normSerial, regionsOf, SOURCES };

// « Contenu pour ce jeu » dans sa page : manuel numérisé et codes de triche.
//
//  - Manuel : d'abord un PDF choisi par l'utilisateur, ou posé à côté de la ROM (« Jeu.pdf », ou dans un
//    sous-dossier « manuels » / « manuals ») ; sinon le manuel numérisé de la collection « manuals »
//    d'archive.org (recherche par titre, gardée 30 jours). Le PDF est téléchargé au premier clic puis gardé.
//  - Triches : base libretro-database (celle de RetroArch), un fichier .cht par jeu, nommé comme No-Intro.
//    La liste des fichiers d'une console est gardée 7 jours ; un fichier lu est gardé 30 jours.
//  - DS / GBA : le code du jeu dans l'en-tête de la ROM (IRBF = Pokémon Version Noire, France) donne le nom
//    No-Intro exact, et celui de la version anglaise pour chercher le manuel (liste gardée 30 jours).
const fs = require('fs');
const path = require('path');
const { pathToFileURL } = require('url');
const { titleKey, candidateKeys } = require('./coverdb');

const DAY = 24 * 3600 * 1000;
const UA = { 'User-Agent': 'launcher-rom' };
const CHT_REPO = 'https://api.github.com/repos/libretro/libretro-database';
const CHT_RAW = 'https://raw.githubusercontent.com/libretro/libretro-database/master/cht';
const IA = 'https://archive.org';
const DAT_RAW = 'https://raw.githubusercontent.com/libretro/libretro-database/master/metadat/no-intro';
// Position du code de jeu (4 caractères) dans l'en-tête de la ROM
const SERIAL_AT = { nds: 0x0c, gba: 0xac };
const DAT_SYSTEMS = { nds: 'Nintendo - Nintendo DS', gba: 'Nintendo - Game Boy Advance' };

// id de console du launcher -> dossier de cht/ dans libretro-database (absent = pas de triches)
const CHT_SYSTEMS = {
  nes: 'Nintendo - Nintendo Entertainment System',
  snes: 'Nintendo - Super Nintendo Entertainment System',
  n64: 'Nintendo - Nintendo 64',
  gb: 'Nintendo - Game Boy',
  gbc: 'Nintendo - Game Boy Color',
  gba: 'Nintendo - Game Boy Advance',
  nds: 'Nintendo - Nintendo DS',
  ps1: 'Sony - PlayStation',
  psp: 'Sony - PlayStation Portable',
  megadrive: 'Sega - Mega Drive - Genesis',
  mastersystem: 'Sega - Master System - Mark III',
  gamegear: 'Sega - Game Gear',
  dreamcast: 'Sega - Dreamcast',
  arcade: 'FBNeo - Arcade Games',
};

// Mots qui désignent une console dans le titre / l'identifiant / les collections d'un manuel d'archive.org
const MANUAL_HINTS = {
  nes: /\bnes\b|nintendo entertainment|famicom/,
  snes: /\bsnes\b|super nintendo|super famicom|manuals_snes/,
  n64: /\bn64\b|nintendo ?64/,
  gb: /\bgame ?boy\b(?! ?(colou?r|advance))|\bgb\b|\bdmg\b/,
  gbc: /game ?boy colou?r|\bgbc\b/,
  gba: /game ?boy ?advance|\bgba\b/,
  nds: /\bnds\b|\bds\b|nintendo ds/,
  '3ds': /\b3ds\b|nintendo 3ds/,
  gamecube: /gamecube|\bngc\b|\bgcn\b/,
  wii: /\bwii\b(?! ?u\b)/,
  wiiu: /\bwii ?u\b/,
  switch: /\bswitch\b/,
  ps1: /playstation(?! ?[2-5]| ?portable)|\bpsx\b|\bps1\b|playstationmanuals/,
  ps2: /playstation ?2|\bps2\b/,
  psp: /\bpsp\b|playstation portable/,
  megadrive: /genesis|mega ?drive/,
  mastersystem: /master ?system/,
  gamegear: /game ?gear/,
  dreamcast: /dreamcast/,
  arcade: /arcade|neo ?geo/,
};
// Mots trop vagues pour une recherche de titre (articles français / anglais, « version », « édition »…)
const WEAK = new Set(['version', 'edition', 'le', 'la', 'les', 'de', 'des', 'du', 'et', 'or', 'of', 'to', 'in', 'on']);

// Lettre de région du code de jeu DS / GBA -> régions No-Intro
const REGION_CODES = { E: ['usa'], P: ['europe'], F: ['france'], D: ['germany'], I: ['italy'], S: ['spain'], J: ['japan'], K: ['korea'], U: ['australia'], O: ['usa', 'europe'], X: ['europe'], Y: ['europe'] };
const DEFAULT_REGIONS = ['usa', 'europe', 'world', 'france'];

/** Clés de titre d'un nom (coverdb) ; une clé d'un seul mot n'est gardée que si c'est le titre complet. */
const keysOf = (name) => candidateKeys(name).filter((k, i) => i === 0 || k.includes(' '));
const flat = (k) => k.replace(/ /g, '');

const tags = (name) => (String(name).match(/\(([^)]*)\)/g) || []).map((t) => t.slice(1, -1).toLowerCase());
/** Groupe entre parenthèses qui désigne un hack (« (Pokemon - Blaze Black (v3.2)) ») et non une région / révision. */
const isHack = (name) => tags(name).some((t) => / - |^v\d|beta|hack/.test(t)) || /\)\s*\(.*\(/.test(name);

/** Code de jeu lu dans l'en-tête d'une ROM DS / GBA (« IRBF »), ou null. */
function romSerial(file, system) {
  const at = SERIAL_AT[system];
  if (at == null || !/\.(nds|gba)$/i.test(file)) return null;
  try {
    const fd = fs.openSync(file, 'r');
    try {
      const b = Buffer.alloc(4);
      if (fs.readSync(fd, b, 0, 4, at) < 4) return null;
      const code = b.toString('latin1');
      return /^[A-Z0-9]{4}$/.test(code) ? code : null;
    } finally { fs.closeSync(fd); }
  } catch {
    return null;
  }
}

/** Index « code de jeu -> noms No-Intro » d'un fichier .dat de libretro. */
function parseDatSerials(text) {
  const out = {};
  let name = null;
  for (const line of String(text).split(/\r?\n/)) {
    let m = line.match(/^\s*name "(.*)"\s*$/);
    if (m) { name = m[1]; continue; }
    m = line.match(/^\s*serial "([A-Z0-9]{4})"\s*$/);
    if (m && name) (out[m[1]] ||= []).push(name);
    if (/^\)/.test(line)) name = null;
  }
  return out;
}

/** Régions voulues pour une ROM : étiquettes du nom, sinon code de jeu dans l'en-tête (DS, GBA). */
function romRegions(file, system) {
  const fromName = tags(path.basename(file)).flatMap((t) => t.split(/\s*,\s*/));
  const known = fromName.map((t) => ({ u: 'usa', e: 'europe', f: 'france', j: 'japan', g: 'germany' }[t] || t))
    .filter((t) => ['usa', 'europe', 'france', 'world', 'japan', 'germany', 'italy', 'spain', 'korea', 'australia'].includes(t));
  if (known.length) return known;
  const code = romSerial(file, system);
  return (code && REGION_CODES[code[3]]) || [];
}

/**
 * Meilleur nom de la liste pour une ROM : clé de titre exacte, sinon tous les mots de la ROM dans le titre
 * (au plus 3 mots en plus), sinon un titre très ressemblant. À clé égale : pas un hack, la bonne région, le plus court.
 */
function bestName(names, base, regions = []) {
  const byKey = new Map();
  for (const n of names) {
    const k = titleKey(n);
    if (!byKey.has(k)) byKey.set(k, []);
    byKey.get(k).push(n);
  }
  const want = [...regions, ...DEFAULT_REGIONS];
  const rank = (n) => {
    const r = tags(n).flatMap((t) => t.split(/\s*,\s*/));
    const i = want.findIndex((w) => r.includes(w));
    return [isHack(n) ? 1 : 0, i < 0 ? want.length : i, n.length];
  };
  const pick = (list) => [...list].sort((a, b) => {
    const ra = rank(a), rb = rank(b);
    return ra[0] - rb[0] || ra[1] - rb[1] || ra[2] - rb[2];
  })[0];

  const byFlat = new Map();
  for (const [k, list] of byKey) byFlat.set(flat(k), [...(byFlat.get(flat(k)) || []), ...list]);
  for (const key of keysOf(base)) {
    if (byKey.has(key)) return pick(byKey.get(key));
    if (byFlat.has(flat(key))) return pick(byFlat.get(flat(key))); // « leafgreen » = « leaf green »
  }
  for (const key of keysOf(base)) {
    const words = key.split(' ');
    if (words.length < 2) continue;
    let best = null;
    let extra = Infinity;
    for (const [k, list] of byKey) {
      const set = new Set(k.split(' '));
      const more = set.size - words.length;
      if (more < 1 || more > 3 || more > extra || !words.every((w) => set.has(w))) continue;
      const cand = more < extra ? list : [...best, ...list];
      best = cand;
      extra = more;
    }
    if (best) return pick(best);
  }
  return null;
}

/** Lit un fichier .cht de RetroArch : groupes (lignes sans code = titres de rubrique) de { desc, code }. */
function parseCht(text) {
  const kv = {};
  const extra = {}; // autres réglages d'un code (adresse, type…) : recopiés tels quels dans RetroArch
  for (const line of String(text).split(/\r?\n/)) {
    const m = line.match(/^\s*(\w+)\s*=\s*"?(.*?)"?\s*$/);
    if (!m) continue;
    kv[m[1]] = m[2];
    const c = m[1].match(/^cheat(\d+)_(\w+)$/);
    if (c && !['desc', 'code', 'enable'].includes(c[2])) (extra[c[1]] ||= {})[c[2]] = m[2];
  }
  const n = Number(kv.cheats) || 0;
  const groups = [];
  let cur = null;
  let count = 0;
  for (let i = 0; i < n; i++) {
    const desc = (kv[`cheat${i}_desc`] || '').trim();
    const code = (kv[`cheat${i}_code`] || '').trim();
    if (!code) {
      if (desc) { cur = { title: desc, cheats: [] }; groups.push(cur); }
      continue;
    }
    if (!cur) { cur = { title: '', cheats: [] }; groups.push(cur); }
    cur.cheats.push({ desc: desc || `Code ${count + 1}`, code, ...(extra[i] ? { extra: extra[i] } : {}) });
    count++;
  }
  return { count, groups: groups.filter((g) => g.cheats.length) };
}

/** Score d'un manuel d'archive.org pour un jeu ; null = ne correspond pas. */
function scoreManual(doc, words, system) {
  const title = String(doc.title || '').normalize('NFD').replace(/[̀-ͯ]/g, '').toLowerCase();
  const flat = title.replace(/[^a-z0-9]+/g, '');
  if (!words.every((w) => new RegExp(`\\b${w}`).test(title) || flat.includes(w))) return null;
  const hay = `${title} ${String(doc.identifier).toLowerCase().replace(/[-_]+/g, ' ')} ${[].concat(doc.collection || []).join(' ').toLowerCase()}`;
  const own = MANUAL_HINTS[system];
  const mine = own ? own.test(hay) : false;
  const other = Object.entries(MANUAL_HINTS).some(([id, re]) => id !== system && re.test(hay) && !(own && own.test(hay)));
  if (other) return null;
  let score = mine ? 3 : 0;
  if (/manual|notice|instruction|booklet|handbook/.test(title)) score += 2;
  if (/guide|strateg|walkthrough|poster|\bmap\b|catalog|magazine|ad\b/.test(title)) score -= 3;
  // Mots du titre en plus : moins c'est mieux (« Pokemon HeartGold manual » avant « Pokemon HeartGold + Pokewalker… »)
  const extra = title.split(/[^a-z0-9]+/).filter((w) => w && !words.includes(w) && !/manual|version|usa|europe|nintendo|ds|case|and|game|the/.test(w)).length;
  score -= extra * 0.1;
  // Langue : anglais ou français d'abord (« (PT-PT) », « [JPN] »… passent après)
  if (/\b(usa|english|eng|uk|europe|france|french|fra)\b/.test(title)) score += 0.5;
  else if (/\b(jpn|japan|pt|de|es|it|nl|sv|ger|spa|ita|kor)\b/.test(title)) score -= 0.5;
  return mine || score >= 2 ? score : null;
}

function createGameContent({ store, cacheDir, fetchImpl = fetch, now = Date.now }) {
  const memo = new Map();

  const readJson = (file) => { try { return JSON.parse(fs.readFileSync(file, 'utf8')); } catch { return null; } };
  const writeJson = (file, data) => { fs.mkdirSync(path.dirname(file), { recursive: true }); fs.writeFileSync(file, JSON.stringify(data)); };
  const getJson = async (url) => {
    const r = await fetchImpl(url, { headers: UA });
    if (!r.ok) throw new Error(`${r.status} sur ${new URL(url).host}`);
    return r.json();
  };
  const download = async (url, file) => {
    const r = await fetchImpl(url, { headers: UA });
    if (!r.ok) throw new Error(`Téléchargement impossible (${r.status})`);
    const buf = Buffer.from(await r.arrayBuffer());
    fs.mkdirSync(path.dirname(file), { recursive: true });
    fs.writeFileSync(`${file}.part`, buf);
    fs.renameSync(`${file}.part`, file);
    return file;
  };
  const once = (key, fn) => {
    if (!memo.has(key)) memo.set(key, fn().finally(() => setTimeout(() => memo.delete(key), 1000)));
    return memo.get(key);
  };
  const romBase = (game) => path.basename(game.file || game.path).replace(/\.[^.]+$/, '');
  // Titre officiel du jeu s'il est identifié avec certitude (pas une simple ressemblance de nom)
  const officialTitle = (game) => (game.ident?.by && game.ident.by !== 'guess' ? game.ident.title : null);

  // ---------- Code de jeu DS / GBA -> noms No-Intro ----------
  async function serialIndex(system) {
    const file = path.join(cacheDir, 'serials', `${system}.json`);
    const cached = readJson(file);
    if (cached && now() - cached.at < 30 * DAY) return cached.serials;
    try {
      const r = await fetchImpl(`${DAT_RAW}/${encodeURIComponent(DAT_SYSTEMS[system])}.dat`, { headers: UA });
      if (!r.ok) throw new Error(`${r.status} sur GitHub`);
      const serials = parseDatSerials(await r.text());
      writeJson(file, { at: now(), serials });
      return serials;
    } catch {
      return cached?.serials || {};
    }
  }

  /** Noms officiels d'une ROM DS / GBA : { own: noms de cette version, english: noms de la version USA / Europe }. */
  async function officialNames(game) {
    const code = DAT_SYSTEMS[game.system] && romSerial(game.path, game.system);
    if (!code) return { own: [], english: [] };
    const idx = await once(`dat|${game.system}`, () => serialIndex(game.system));
    const pick = (list) => (list || []).filter((n) => !isHack(n) && !/\b(demo|kiosk|beta|proto|pirate)\b/i.test(n));
    const english = ['E', 'O', 'P', 'X', 'Y'].map((r) => pick(idx[code.slice(0, 3) + r])).find((l) => l.length) || [];
    return { own: pick(idx[code]), english };
  }

  // ---------- Triches ----------
  async function chtNames(system) {
    const file = path.join(cacheDir, 'cheats', `${system}.json`);
    const cached = readJson(file);
    if (cached && now() - cached.at < 7 * DAY) return cached.names;
    try {
      const root = await getJson(`${CHT_REPO}/contents/cht`);
      const dir = root.find((d) => d.name === CHT_SYSTEMS[system]);
      if (!dir) return [];
      const tree = await getJson(`${CHT_REPO}/git/trees/${dir.sha}`);
      const names = tree.tree.filter((t) => t.type === 'blob' && t.path.endsWith('.cht')).map((t) => t.path.slice(0, -4));
      writeJson(file, { at: now(), names });
      return names;
    } catch (e) {
      if (cached) return cached.names; // hors ligne : la vieille liste suffit
      throw e;
    }
  }

  async function cheats(game) {
    if (!CHT_SYSTEMS[game.system]) return { status: 'unsupported' };
    try {
      const names = await chtNames(game.system);
      const regions = romRegions(game.path, game.system);
      const official = await officialNames(game);
      // Les fichiers .cht portent le nom No-Intro : le titre officiel du jeu identifié y est tel quel
      const canon = officialTitle(game);
      const name = (canon && names.includes(canon) ? canon : null)
        || official.own.find((n) => names.includes(n))
        || (canon && bestName(names, canon, regions))
        || official.own.map((n) => bestName(names, n, regions)).find(Boolean)
        || bestName(names, romBase(game), regions);
      if (!name) return { status: 'none' };
      const file = path.join(cacheDir, 'cheats', game.system, `${name.replace(/[<>:"/\\|?*]/g, '_')}.cht`);
      let text = null;
      try { if (now() - fs.statSync(file).mtimeMs < 30 * DAY) text = fs.readFileSync(file, 'utf8'); } catch {}
      if (text == null) {
        try {
          const r = await fetchImpl(`${CHT_RAW}/${encodeURIComponent(CHT_SYSTEMS[game.system])}/${encodeURIComponent(`${name}.cht`)}`, { headers: UA });
          if (!r.ok) throw new Error(`${r.status} sur GitHub`);
          text = await r.text();
          fs.mkdirSync(path.dirname(file), { recursive: true });
          fs.writeFileSync(file, text);
        } catch (e) {
          if (!fs.existsSync(file)) throw e;
          text = fs.readFileSync(file, 'utf8');
        }
      }
      const parsed = parseCht(text);
      return parsed.count ? { status: 'ok', name, ...parsed } : { status: 'none' };
    } catch (e) {
      return { status: 'error', error: e.message };
    }
  }

  // ---------- Manuel ----------
  function localManual(game) {
    const custom = store.data.manuals?.[game.path];
    if (custom && fs.existsSync(custom)) return custom;
    const dir = path.dirname(game.path);
    const base = romBase(game);
    for (const f of [path.join(dir, `${base}.pdf`), path.join(dir, 'manuels', `${base}.pdf`), path.join(dir, 'manuals', `${base}.pdf`)]) {
      if (fs.existsSync(f)) return f;
    }
    return null;
  }

  /** Manuel d'archive.org : d'après le nom anglais officiel (DS / GBA) puis le nom de la ROM. */
  async function searchManual(game) {
    const { english } = await officialNames(game);
    const tried = new Set();
    for (const base of [...english.slice(0, 1), officialTitle(game), romBase(game)].filter(Boolean)) {
      // Du nom complet au plus nettoyé (« Pokémon Or HeartGold - ROM Hélio » -> « pokemon or heartgold »)
      for (const k of keysOf(base)) {
        const words = [...new Set(k.split(' '))].filter((w) => !WEAK.has(w) && (w.length > 1 || /\d/.test(w)));
        if (!words.length || tried.has(words.join(' '))) continue;
        tried.add(words.join(' '));
        const doc = await searchManualFor(game.system, words);
        if (doc) return doc;
      }
    }
    return null;
  }

  async function searchManualFor(system, words) {
    const cacheFile = path.join(cacheDir, 'manuals.json');
    const cache = readJson(cacheFile) || {};
    const key = `${system}|${words.join(' ')}`;
    const hit = cache[key];
    if (hit && now() - hit.at < (hit.doc ? 30 : 7) * DAY) return hit.doc;

    const search = async (q) => {
      const url = `${IA}/advancedsearch.php?q=${encodeURIComponent(q)}&fl[]=identifier&fl[]=title&fl[]=collection&rows=60&output=json`;
      return (await getJson(url)).response?.docs || [];
    };
    const scope = 'collection:(manuals) AND mediatype:(texts)';
    const docs = await search(`${scope} AND ${words.map((w) => `title:(${w}*)`).join(' AND ')}`);
    let best = null;
    let top = -Infinity;
    for (const d of docs) {
      const s = scoreManual(d, words, system);
      if (s != null && s > top) { top = s; best = d; }
    }
    const doc = best ? { id: best.identifier, title: best.title } : null;
    cache[key] = { at: now(), doc };
    writeJson(cacheFile, cache);
    return doc;
  }

  /** Vignette (première page) d'un manuel d'archive.org, gardée sur disque : l'appli n'affiche que des fichiers locaux. */
  async function thumb(id) {
    const file = path.join(cacheDir, 'manuals', `${id}.jpg`);
    if (fs.existsSync(file)) return file;
    try { return await download(`${IA}/services/img/${encodeURIComponent(id)}`, file); } catch { return null; }
  }

  async function manual(game) {
    const local = localManual(game);
    if (local) return { status: 'ok', source: 'local', title: path.basename(local), file: local, custom: !!store.data.manuals?.[game.path] };
    try {
      const doc = await once(`m|${game.path}`, () => searchManual(game));
      if (!doc) return { status: 'none' };
      return { status: 'ok', source: 'archive', id: doc.id, title: doc.title, url: `${IA}/details/${doc.id}`, thumb: await thumb(doc.id).then((f) => f && pathToFileURL(f).href) };
    } catch (e) {
      return { status: 'error', error: e.message };
    }
  }

  /**
   * Fichier à ouvrir pour lire le manuel : le PDF local, ou celui d'archive.org (téléchargé une fois).
   * Sans PDF dans l'archive : { url } de la liseuse en ligne d'archive.org.
   */
  async function manualFile(game, id) {
    const local = localManual(game);
    if (local) return { file: local };
    const file = path.join(cacheDir, 'manuals', `${id}.pdf`);
    if (fs.existsSync(file)) return { file };
    const meta = await getJson(`${IA}/metadata/${encodeURIComponent(id)}`);
    const pdf = (meta.files || []).filter((f) => /\.pdf$/i.test(f.name))
      .sort((a, b) => (a.source === 'original' ? 0 : 1) - (b.source === 'original' ? 0 : 1))[0];
    if (!pdf) return { url: `${IA}/embed/${encodeURIComponent(id)}` };
    return { file: await once(`pdf|${id}`, () => download(`${IA}/download/${encodeURIComponent(id)}/${pdf.name.split('/').map(encodeURIComponent).join('/')}`, file)) };
  }

  return {
    cheats,
    manual,
    manualFile,
    setManual(gamePath, file) {
      const manuals = { ...(store.data.manuals || {}) };
      if (file) manuals[gamePath] = file; else delete manuals[gamePath];
      store.update({ manuals });
    },
  };
}

module.exports = { createGameContent, parseCht, parseDatSerials, bestName, scoreManual, romRegions, romSerial, CHT_SYSTEMS };

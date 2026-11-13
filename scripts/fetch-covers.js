// Construit la base de jaquettes `jaquettes/` : les jeux les plus courants de chaque console (5000 max).
//
//   npm run covers                      toutes les consoles
//   npm run covers -- --only nes,snes   seulement certaines
//   npm run covers -- --max 2000        autre limite par console
//
// Lancé par Electron (pour redimensionner les images sans dépendance) : `electron scripts/fetch-covers.js`.
// Reprend là où il s'est arrêté : les images déjà présentes ne sont pas retéléchargées.
//
// Sources :
//   - libretro-thumbnails (github.com/libretro-thumbnails) : jaquettes nommées comme les ROMs No-Intro / Redump.
//   - Switch : titledb (github.com/blawar/titledb), icône eShop de chaque jeu, indexée par id de titre.
//   - Arcade : base FBNeo de libretro-database pour retrouver le titre d'un zip (sf2ce.zip -> Street Fighter II'…).
//
// « Les plus courants » : il n'existe pas de compteur de popularité, on classe chaque jeu par
// sa diffusion : nombre de régions où il est sorti, sortie occidentale, nombre de versions/clones.
const { app, nativeImage } = require('electron');
const fs = require('fs');
const os = require('os');
const path = require('path');
const { titleKey, DEFAULT_DIR } = require('../lib/coverdb');

const LIBRETRO = {
  nes: 'Nintendo - Nintendo Entertainment System',
  snes: 'Nintendo - Super Nintendo Entertainment System',
  n64: 'Nintendo - Nintendo 64',
  gb: 'Nintendo - Game Boy',
  gbc: 'Nintendo - Game Boy Color',
  gba: 'Nintendo - Game Boy Advance',
  nds: 'Nintendo - Nintendo DS',
  '3ds': 'Nintendo - Nintendo 3DS',
  gamecube: 'Nintendo - GameCube',
  wii: 'Nintendo - Wii',
  wiiu: 'Nintendo - Wii U',
  ps1: 'Sony - PlayStation',
  ps2: 'Sony - PlayStation 2',
  psp: 'Sony - PlayStation Portable',
  megadrive: 'Sega - Mega Drive - Genesis',
  mastersystem: 'Sega - Master System - Mark III',
  gamegear: 'Sega - Game Gear',
  dreamcast: 'Sega - Dreamcast',
  arcade: 'FBNeo - Arcade Games',
};
const FBNEO_DAT = 'https://raw.githubusercontent.com/libretro/libretro-database/master/metadat/fbneo-split/FBNeo%20-%20Arcade%20Games.dat';
const TITLEDB = (region) => `https://raw.githubusercontent.com/blawar/titledb/master/${region}.json`;
const SWITCH_REGIONS = ['US.en', 'GB.en'];
// Éditions Switch 2 (pas émulées) et packs « jeu + abonnement / DLC »
const SWITCH_SKIP = /Switch 2 Edition|\s\+\s.*\b(membership|online|pass|bundle|dlc|expansion|season)\b|\bbundle\b/i;

// ---------- options ----------
const argv = process.argv.slice(2);
const opt = (name, def) => {
  const i = argv.indexOf(`--${name}`);
  return i >= 0 && argv[i + 1] ? argv[i + 1] : def;
};
const MAX = Number(opt('max', 5000));
const WIDTH = Number(opt('width', 320));
const OUT = path.resolve(opt('out', DEFAULT_DIR));
const ONLY = opt('only', '') ? opt('only', '').split(',').map((s) => s.trim()) : [...Object.keys(LIBRETRO), 'switch'];
const CACHE = path.join(os.tmpdir(), 'launcher-rom-covers');
const CONCURRENCY = 16;
const DRY = argv.includes('--dry'); // classe sans rien télécharger

// ---------- réseau ----------
const UA = { 'User-Agent': 'launcher-rom-covers' };
async function get(url, { json = false, headers = {} } = {}) {
  let last;
  for (let attempt = 0; attempt < 4; attempt++) {
    try {
      const res = await fetch(url, { headers: { ...UA, ...headers } });
      if (res.status === 404) return null;
      if (!res.ok) throw new Error(`HTTP ${res.status}`);
      return json ? await res.json() : Buffer.from(await res.arrayBuffer());
    } catch (e) {
      last = e;
      await new Promise((r) => setTimeout(r, 1000 * (attempt + 1)));
    }
  }
  throw new Error(`${url} : ${last.message}`);
}

/** Téléchargement gardé en cache (gros fichiers de listes). */
async function cached(name, url, opts) {
  fs.mkdirSync(CACHE, { recursive: true });
  const f = path.join(CACHE, name);
  if (fs.existsSync(f) && Date.now() - fs.statSync(f).mtimeMs < 7 * 864e5) {
    const buf = fs.readFileSync(f);
    return opts?.json ? JSON.parse(buf) : buf;
  }
  const data = await get(url, opts);
  if (data == null) throw new Error(`Introuvable : ${url}`);
  fs.writeFileSync(f, opts?.json ? JSON.stringify(data) : data);
  return data;
}

async function pool(items, fn) {
  let i = 0;
  const workers = Array.from({ length: CONCURRENCY }, async () => {
    while (i < items.length) await fn(items[i++]);
  });
  await Promise.all(workers);
}

/** Télécharge une image, la réduit à WIDTH de large et l'enregistre en JPEG. */
async function saveImage(urls, dest) {
  if (fs.existsSync(dest)) return true;
  for (const url of urls) {
    let buf;
    try {
      buf = await get(url);
    } catch {
      continue;
    }
    if (!buf) continue;
    let img = nativeImage.createFromBuffer(buf);
    if (img.isEmpty()) continue;
    if (img.getSize().width > WIDTH) img = img.resize({ width: WIDTH, quality: 'good' });
    fs.writeFileSync(dest, img.toJPEG(85));
    return true;
  }
  return false;
}

const safeFile = (s) => s.replace(/[™®©]/g, '').replace(/[<>:"/\\|?*\x00-\x1f]/g, '_').replace(/\s+/g, ' ').trim().slice(0, 150);

// ---------- classement des jeux libretro ----------
// Versions à écarter : hacks, protos, démos, bornes de démonstration…
const JUNK = /\((?:[^)]*\b(?:beta|proto|prototype|demo|sample|kiosk|pirate|hack|hacked|bootleg|aftermarket|homebrew|program|test|debug|preview|promo|trial|unl|unlicensed)\b[^)]*)\)|\[(?:h|b|t|f|o|p|a|cr|tr)\d*\b[^\]]*\]/i;
const REGIONS = ['France', 'Europe', 'World', 'USA', 'Canada', 'UK', 'Australia', 'Germany', 'Spain', 'Italy', 'Netherlands', 'Sweden', 'Brazil', 'Korea', 'Asia', 'China', 'Taiwan', 'Japan'];
const WESTERN = new Set(['France', 'Europe', 'World', 'USA', 'UK', 'Canada', 'Australia', 'Germany', 'Spain', 'Italy']);
const regionsOf = (name) => {
  const tags = [...name.matchAll(/\(([^)]*)\)/g)].map((m) => m[1]).join(',');
  return REGIONS.filter((r) => new RegExp(`\\b${r}\\b`).test(tags));
};
const regionRank = (name) => {
  const rs = regionsOf(name);
  const idx = rs.length ? Math.min(...rs.map((r) => REGIONS.indexOf(r))) : REGIONS.length - 1;
  return idx;
};

function rankLibretro(entries, system) {
  const groups = new Map();
  for (const e of entries) {
    if (JUNK.test(e.name)) continue;
    const key = titleKey(e.name);
    if (!key) continue;
    if (!groups.has(key)) groups.set(key, { key, variants: [] });
    groups.get(key).variants.push(e);
  }
  for (const g of groups.values()) {
    const regions = new Set(g.variants.flatMap((v) => regionsOf(v.name)));
    const western = [...regions].filter((r) => WESTERN.has(r)).length;
    g.score = regions.size + western * 2 + (regions.has('USA') ? 2 : 0) + (regions.has('Europe') || regions.has('France') ? 2 : 0)
      + Math.min(g.variants.length, system === 'arcade' ? 12 : 4) * (system === 'arcade' ? 1 : 0.25);
    // Jaquette retenue : région la plus proche (France > Europe > Monde > USA…), vrai fichier plutôt que lien
    g.order = [...g.variants].sort((a, b) => (a.link - b.link) || (regionRank(a.name) - regionRank(b.name)) || (a.name.length - b.name.length));
    g.pick = g.order[0];
  }
  return [...groups.values()].sort((a, b) => b.score - a.score || a.key.localeCompare(b.key)).slice(0, MAX);
}

async function buildLibretro(system) {
  const source = LIBRETRO[system];
  const repo = source.replace(/ /g, '_');
  const headers = process.env.GITHUB_TOKEN ? { Authorization: `Bearer ${process.env.GITHUB_TOKEN}` } : {};
  const tree = await cached(`${repo}.tree.json`, `https://api.github.com/repos/libretro-thumbnails/${repo}/git/trees/HEAD?recursive=1`, { json: true, headers });
  const entries = tree.tree
    .filter((x) => x.type === 'blob' && x.path.startsWith('Named_Boxarts/') && x.path.endsWith('.png'))
    .map((x) => ({ name: x.path.slice('Named_Boxarts/'.length, -4), link: x.mode === '120000' ? 1 : 0 }));
  const top = rankLibretro(entries, system);
  if (DRY) return log(system, `${entries.length} images, ${top.length} retenues. Ex : ${top.slice(0, 8).map((g) => g.pick.name).join(' | ')}`);

  const dir = path.join(OUT, system);
  fs.mkdirSync(dir, { recursive: true });
  const keys = {};
  const ids = {};
  let done = 0;
  let failed = 0;
  const missed = [];
  await pool(top, async (g) => {
    // Image absente ou illisible : on essaie les autres versions régionales du jeu
    let saved = null;
    for (const v of g.order.slice(0, 4)) {
      const file = `${safeFile(v.name)}.jpg`;
      let target = v.name;
      // Lien symbolique du dépôt : son contenu est le nom de l'image visée
      if (v.link && !fs.existsSync(path.join(dir, file))) {
        const ref = await get(`https://raw.githubusercontent.com/libretro-thumbnails/${repo}/master/Named_Boxarts/${encodeURIComponent(v.name)}.png`).catch(() => null);
        const to = ref && ref.length < 400 ? path.posix.basename(ref.toString('utf8').trim()) : '';
        if (to.endsWith('.png')) target = to.slice(0, -4);
      }
      const enc = encodeURIComponent(target);
      const ok = await saveImage([
        `https://thumbnails.libretro.com/${encodeURIComponent(source)}/Named_Boxarts/${enc}.png`,
        `https://raw.githubusercontent.com/libretro-thumbnails/${repo}/master/Named_Boxarts/${enc}.png`,
      ], path.join(dir, file));
      if (ok) { saved = file; break; }
    }
    if (saved) keys[g.key] = saved; else { failed++; missed.push(g.pick.name); }
    if (++done % 250 === 0) log(system, `${done}/${top.length}`);
  });

  // Arcade : nom court du zip (sf2ce) -> jaquette du titre
  if (system === 'arcade') {
    const dat = (await cached('fbneo.dat', FBNEO_DAT)).toString('utf8');
    for (const m of dat.matchAll(/game \(\s*name "((?:[^"\\]|\\.)*)"[\s\S]*?rom \( name (\S+)\.zip/g)) {
      const file = keys[titleKey(m[1].replace(/:/g, '_'))];
      if (file) ids[m[2].toLowerCase()] = file;
    }
  }
  writeIndex(system, ranked(top.map((g) => g.key), keys), ids, source);
  if (missed.length) log(system, `sans image : ${missed.slice(0, 5).join(' | ')}${missed.length > 5 ? '…' : ''}`);
  log(system, `${Object.keys(keys).length} jaquettes${failed ? `, ${failed} échecs` : ''}${system === 'arcade' ? `, ${Object.keys(ids).length} zips reconnus` : ''}`);
}

// ---------- Switch ----------
async function buildSwitch() {
  const titles = new Map();
  for (const region of SWITCH_REGIONS) {
    const db = await cached(`titledb-${region}.json`, TITLEDB(region), { json: true });
    for (const t of Object.values(db)) {
      if (!t?.id || !/^0100[0-9A-F]{9}000$/i.test(t.id) || !t.name || t.isDemo || !(t.iconUrl || t.bannerUrl)) continue;
      if (SWITCH_SKIP.test(t.name)) continue;
      const id = t.id.toUpperCase();
      const name = t.name.replace(/^retail only\s*[:_-]?\s*/i, '').trim();
      const prev = titles.get(id);
      // Premier nom gardé pour l'image (base US d'abord), tous les noms servent à la recherche
      titles.set(id, { ...t, ...prev, id, name: prev?.name || name, names: [...new Set([...(prev?.names || []), name])], regions: (prev?.regions || 0) + 1 });
    }
  }
  // Diffusion : sorti dans plusieurs régions, nombre de langues, taille (les gros jeux sont les jeux en boîte)
  const score = (t) => t.regions * 4 + (t.languages?.length || 0) + Math.log2(1 + (t.size || 0) / 1e8) * 2 + (t.publisher === 'Nintendo' ? 6 : 0);
  const top = [...titles.values()].sort((a, b) => score(b) - score(a)).slice(0, MAX);
  if (DRY) return log('switch', `${titles.size} jeux, ${top.length} retenus. Ex : ${top.slice(0, 8).map((t) => t.name).join(' | ')} … dernier : ${top.at(-1).name}`);

  const dir = path.join(OUT, 'switch');
  fs.mkdirSync(dir, { recursive: true });
  const keys = {};
  const ids = {};
  let done = 0;
  let failed = 0;
  await pool(top, async (t) => {
    const file = `${safeFile(t.name)} [${t.id}].jpg`;
    const ok = await saveImage([t.iconUrl, t.bannerUrl].filter(Boolean), path.join(dir, file));
    if (ok) ids[t.id] = file; else failed++;
    if (++done % 250 === 0) log('switch', `${done}/${top.length}`);
  });
  // Titre -> jaquette, du plus diffusé au moins diffusé (à titre égal, le plus diffusé garde la clé)
  for (const t of top) {
    for (const name of t.names) {
      const k = titleKey(name);
      if (k && ids[t.id] && !keys[k]) keys[k] = ids[t.id];
    }
  }
  writeIndex('switch', keys, ids, 'titledb (icônes eShop)');
  log('switch', `${Object.keys(ids).length} jaquettes${failed ? `, ${failed} échecs` : ''}`);
}

/** Clés rangées dans l'ordre du classement (la recherche approchée départage par cet ordre). */
const ranked = (order, keys) => Object.fromEntries(order.filter((k) => keys[k]).map((k) => [k, keys[k]]));

function writeIndex(system, keys, ids, source) {
  const idx = { system, source, built: new Date().toISOString(), keys, ids };
  fs.writeFileSync(path.join(OUT, system, 'index.json'), JSON.stringify(idx));
}

const log = (system, msg) => console.log(`[${system}] ${msg}`);

app.disableHardwareAcceleration();
app.whenReady().then(async () => {
  let code = 0;
  for (const system of ONLY) {
    try {
      if (system === 'switch') await buildSwitch();
      else if (LIBRETRO[system]) await buildLibretro(system);
      else log(system, 'console inconnue');
    } catch (e) {
      code = 1;
      log(system, `ERREUR ${e.message}`);
    }
  }
  app.exit(code);
});

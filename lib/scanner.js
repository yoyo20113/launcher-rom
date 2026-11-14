// Scan des dossiers de ROMs -> liste de jeux { path, name, system, cover }
const fs = require('fs');
const path = require('path');
const { pathToFileURL } = require('url');
const { SYSTEMS, byId } = require('./systems');
const { createCoverDb } = require('./coverdb');
const { sniffSystem } = require('./romid');

// Formats partagés dont le contenu dit la console (GameCube / Wii / PS1 / PS2 / PSP)
const SNIFF_EXT = new Set(['.iso', '.bin', '.img', '.cso', '.ciso', '.rvz', '.gcz', '.wbfs', '.cue', '.m3u', '.pbp']);
// Identifications assez sûres pour remplacer le nom du fichier par le nom officiel
const SURE = new Set(['manual', 'crc', 'serial', 'id', 'name']);

// Base de jaquettes fournie (index chargés une fois par console, gardés entre deux scans)
const defaultCoverDb = createCoverDb();

const IMAGE_EXT = new Set(['.png', '.jpg', '.jpeg', '.webp']);
const MAX_DEPTH = 6;
// Fichiers "pistes" qui ne sont pas des jeux quand un index (.cue/.gdi/.m3u) est présent
const TRACK_EXT = new Set(['.bin', '.img', '.raw']);
const INDEX_EXT = ['.cue', '.gdi', '.m3u', '.ccd'];
// Disques d'un jeu multi-CD quand une playlist .m3u est présente
const M3U_PARTS = new Set(['.cue', '.chd', '.ccd']);

// extension -> systèmes qui la revendiquent sans ambiguïté
const uniqueExt = new Map();
for (const s of SYSTEMS) {
  for (const e of s.ext) {
    if (!uniqueExt.has(e)) uniqueExt.set(e, []);
    uniqueExt.get(e).push(s.id);
  }
}

function normalize(str) {
  return str.toLowerCase().replace(/[_\-.]+/g, ' ').replace(/\s+/g, ' ').trim();
}

// Cherche une console d'après les noms de dossiers du chemin (du plus proche au plus lointain)
function systemFromPath(dirSegments) {
  for (let i = dirSegments.length - 1; i >= 0; i--) {
    const seg = normalize(dirSegments[i]);
    for (const s of SYSTEMS) {
      if (s.id === seg || s.aliases.includes(seg)) return s.id;
    }
  }
  return null;
}

function accepts(system, ext) {
  const s = byId[system];
  return !!s && (s.ext.includes(ext) || s.shared.includes(ext));
}

// Retire les tags (USA), [!], (Rev 1)... pour un nom propre
// « Legend of Zelda, The - A Link to the Past (USA) » -> « The Legend of Zelda - A Link to the Past »
function cleanName(base) {
  const cleaned = base
    .replace(/\s*[\(\[][^\)\]]*[\)\]]/g, '')
    .replace(/_/g, ' ')
    .replace(/^(.+?),\s*(The|A|An|Le|La|Les)(\s+-\s+.+)?$/i, '$2 $1$3')
    .replace(/\s+/g, ' ')
    .trim();
  return cleaned || base;
}

// Jeu Wii U décompressé (<jeu>/code/U-King.rpx) : le vrai titre est dans <jeu>/meta/meta.xml
function wiiuTitle(codeDir) {
  try {
    const xml = fs.readFileSync(path.join(codeDir, '..', 'meta', 'meta.xml'), 'utf8');
    for (const lang of ['fr', 'en']) {
      const m = xml.match(new RegExp(`<longname_${lang}[^>]*>([^<]+)</longname_${lang}>`));
      const t = m?.[1].replace(/\s+/g, ' ').trim();
      if (t) return t;
    }
  } catch { /* pas un dossier de jeu Wii U */ }
  return null;
}

// Deux jeux de la même console qui ont le même nom (USA / Europe, Rev 1...) : on ajoute ce qui les distingue
// (étiquettes du nom officiel si le jeu est identifié et seul de sa version, sinon du nom de fichier :
// un original et son hack ont le même nom officiel, c'est le nom du fichier qui les distingue)
function disambiguate(games) {
  const groups = new Map();
  for (const g of games) {
    const key = `${g.system}|${g.name.toLowerCase()}`;
    if (!groups.has(key)) groups.set(key, []);
    groups.get(key).push(g);
  }
  const official = (g) => (g.ident && SURE.has(g.ident.by) && g.ident.title) || null;
  for (const [key, group] of groups) {
    if (group.length < 2) continue;
    const count = new Map();
    for (const g of group) if (official(g)) count.set(official(g), (count.get(official(g)) || 0) + 1);
    for (const g of group) {
      const source = official(g) && count.get(official(g)) === 1 ? official(g) : g.base;
      const tags = (source.match(/[\(\[][^\)\]]*[\)\]]/g) || []).map((t) => t.slice(1, -1)).filter((t) => t !== '!');
      // Versions d'un même jeu : l'interface les regroupe et demande laquelle lancer
      g.group = key;
      g.groupTitle = g.name;
      g.versionLabel = tags.join(', ') || g.file;
      if (tags.length) g.name = `${g.name} (${tags.join(', ')})`;
    }
  }
}

function readDirSafe(dir) {
  try {
    return fs.readdirSync(dir, { withFileTypes: true });
  } catch {
    return [];
  }
}

/**
 * @param {Array<{path:string, system:string}>} romFolders  system = 'auto' ou id de console
 * @param {{coverDb?: object|null, identify?: Function|null}} [opts]
 *   coverDb  : base de jaquettes (null = aucune)
 *   identify : (jeu) -> { title, by } | null, voir identify.js (absent = noms de fichiers seulement)
 * @returns {{games: object[], unknown: string[], missingFolders: string[]}}
 *   chaque jeu : { path, file, base, name, system, cover?, ident? } ; ident = { by, title } si la liste de sa console est là
 */
function scanLibrary(romFolders, { coverDb = defaultCoverDb, identify = null } = {}) {
  const games = [];
  const unknown = [];
  const missingFolders = [];
  const images = new Map(); // "dir|basename" -> chemin image
  const seen = new Set();

  for (const folder of romFolders) {
    const root = folder.path;
    if (!fs.existsSync(root)) {
      missingFolders.push(root);
      continue;
    }
    const forced = folder.system && folder.system !== 'auto' ? folder.system : null;
    const rootSegments = [path.basename(root)];

    const walk = (dir, segments, depth) => {
      const entries = readDirSafe(dir);
      const files = entries.filter((e) => e.isFile()).map((e) => e.name);
      const exts = new Set(files.map((f) => path.extname(f).toLowerCase()));
      const hasIndex = INDEX_EXT.some((e) => exts.has(e));
      const hasM3u = exts.has('.m3u');

      for (const file of files) {
        const ext = path.extname(file).toLowerCase();
        const base = path.basename(file, path.extname(file));
        const full = path.join(dir, file);

        if (IMAGE_EXT.has(ext)) {
          images.set(`${dir.toLowerCase()}|${base.toLowerCase()}`, full);
          continue;
        }
        // Pistes d'un jeu multi-fichiers : on ne garde que l'index
        if (hasIndex && TRACK_EXT.has(ext)) continue;
        if (hasM3u && M3U_PARTS.has(ext)) continue;

        let system = null;
        if (forced) {
          if (accepts(forced, ext)) system = forced;
        } else {
          const fromPath = systemFromPath(segments);
          if (fromPath && accepts(fromPath, ext)) system = fromPath;
          else if (uniqueExt.get(ext)?.length === 1) system = uniqueExt.get(ext)[0];
          else if (SNIFF_EXT.has(ext)) {
            const sniffed = sniffSystem(full);
            if (sniffed && accepts(sniffed, ext)) system = sniffed;
          }
        }

        if (!system) {
          if (ext && !['.txt', '.nfo', '.dat', '.xml', '.sav', '.srm', '.state', '.ini', '.cfg'].includes(ext)) {
            unknown.push(full);
          }
          continue;
        }
        const key = full.toLowerCase();
        if (seen.has(key)) continue;
        seen.add(key);
        const title = ext === '.rpx' ? wiiuTitle(dir) : null;
        games.push({ path: full, file, base, name: title || cleanName(base), system, root, dir, ...(title && { lookup: title }) });
      }

      if (depth >= MAX_DEPTH) return;
      for (const e of entries) {
        if (e.isDirectory()) walk(path.join(dir, e.name), [...segments, e.name], depth + 1);
      }
    };
    walk(root, rootSegments, 0);
  }

  // Nom : celui du jeu identifié (liste officielle), sinon celui du fichier nettoyé.
  // Jaquettes : <dossier>/<nom>.png, <dossier>/covers/<nom>.png, <racine>/covers/<nom>.png,
  // sinon la base fournie avec le launcher (jaquettes/) : d'après le titre officiel si le jeu est identifié,
  // sinon d'après le nom de la ROM
  for (const g of games) {
    const id = identify ? identify(g) : null;
    if (id) g.ident = { by: id.by, title: id.title };
    const sure = !!id?.title && SURE.has(id.by);
    if (sure && !g.lookup) g.name = cleanName(id.title);
    const b = g.base.toLowerCase();
    const candidates = [g.dir, path.join(g.dir, 'covers'), path.join(g.root, 'covers'), path.join(g.root, 'covers', g.system)];
    for (const d of candidates) {
      const hit = images.get(`${d.toLowerCase()}|${b}`);
      if (hit) {
        g.cover = pathToFileURL(hit).href;
        break;
      }
    }
    if (!g.cover && coverDb) {
      // Switch / arcade : l'identifiant dans le nom (id de titre, nom court) est le plus sûr
      const byId = ['switch', 'arcade'].includes(g.system) ? coverDb.byId(g.system, g.system === 'arcade' ? g.base.toLowerCase() : null) : null;
      // Jeu identifié : seulement la jaquette de ce titre exact (jamais celle d'un jeu ressemblant)
      const hit = byId || (id?.title && coverDb.exact(g.system, id.title)) || (!sure && coverDb.find(g.system, g.lookup || g.base));
      if (hit) g.cover = pathToFileURL(hit).href;
    }
    delete g.root;
    delete g.dir;
    delete g.lookup;
  }

  disambiguate(games);
  games.sort((a, b) => a.name.localeCompare(b.name, 'fr', { sensitivity: 'base' }));
  return { games, unknown, missingFolders };
}

module.exports = { scanLibrary, systemFromPath, cleanName };

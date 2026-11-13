// Scan des dossiers de ROMs -> liste de jeux { path, name, system, cover }
const fs = require('fs');
const path = require('path');
const { pathToFileURL } = require('url');
const { SYSTEMS, byId } = require('./systems');
const { createCoverDb } = require('./coverdb');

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
function cleanName(base) {
  const cleaned = base.replace(/\s*[\(\[][^\)\]]*[\)\]]/g, '').replace(/_/g, ' ').trim();
  return cleaned || base;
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
 * @param {{coverDb?: object|null}} [opts]  base de jaquettes (null = aucune)
 * @returns {{games: object[], unknown: string[], missingFolders: string[]}}
 */
function scanLibrary(romFolders, { coverDb = defaultCoverDb } = {}) {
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
        games.push({ path: full, file, base, name: cleanName(base), system, root, dir });
      }

      if (depth >= MAX_DEPTH) return;
      for (const e of entries) {
        if (e.isDirectory()) walk(path.join(dir, e.name), [...segments, e.name], depth + 1);
      }
    };
    walk(root, rootSegments, 0);
  }

  // Jaquettes : <dossier>/<nom>.png, <dossier>/covers/<nom>.png, <racine>/covers/<nom>.png,
  // sinon la base fournie avec le launcher (jaquettes/), retrouvée d'après le nom de la ROM
  for (const g of games) {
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
      const hit = coverDb.find(g.system, g.base);
      if (hit) g.cover = pathToFileURL(hit).href;
    }
    delete g.root;
    delete g.dir;
  }

  games.sort((a, b) => a.name.localeCompare(b.name, 'fr', { sensitivity: 'base' }));
  return { games, unknown, missingFolders };
}

module.exports = { scanLibrary, systemFromPath, cleanName };

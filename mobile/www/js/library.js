// Fichiers scannés -> jeux. Même règles que la version PC (lib/scanner.js), sans lire le contenu des fichiers :
//   - extension propre à une console (.sfc, .gba, .nds, .nsp…) ;
//   - format partagé (.iso, .chd, .zip…) : console d'après le nom d'un dossier (ROMs/PS2/jeu.iso) ;
//   - ou console forcée pour tout un dossier (réglages).
// Pistes d'un jeu multi-fichiers : seul l'index (.cue / .gdi / .m3u) est gardé.
(function (root, factory) {
  if (typeof module === 'object' && module.exports) module.exports = factory(require('../../../lib/systems'));
  else (root.LR = root.LR || {}).library = factory(root.LRShared.systems);
})(typeof window !== 'undefined' ? window : globalThis, function (shared) {
  const { SYSTEMS, byId } = shared;

  const IMAGE_EXT = new Set(['.png', '.jpg', '.jpeg', '.webp']);
  const TRACK_EXT = new Set(['.bin', '.img', '.raw']);
  const INDEX_EXT = ['.cue', '.gdi', '.m3u', '.ccd'];
  const M3U_PARTS = new Set(['.cue', '.chd', '.ccd']);
  const IGNORED_EXT = new Set(['.txt', '.nfo', '.dat', '.xml', '.sav', '.srm', '.state', '.ini', '.cfg', '.json', '.db', '.nomedia']);

  const uniqueExt = new Map();
  for (const s of SYSTEMS) {
    for (const e of s.ext) {
      if (!uniqueExt.has(e)) uniqueExt.set(e, []);
      uniqueExt.get(e).push(s.id);
    }
  }

  const extOf = (name) => {
    const i = name.lastIndexOf('.');
    return i > 0 ? name.slice(i).toLowerCase() : '';
  };
  const baseOf = (name) => {
    const i = name.lastIndexOf('.');
    return i > 0 ? name.slice(0, i) : name;
  };
  const normalize = (str) => str.toLowerCase().replace(/[_\-.]+/g, ' ').replace(/\s+/g, ' ').trim();

  function systemFromPath(dirs) {
    for (let i = dirs.length - 1; i >= 0; i--) {
      const seg = normalize(dirs[i]);
      for (const s of SYSTEMS) if (s.id === seg || s.aliases.includes(seg)) return s.id;
    }
    return null;
  }

  function accepts(system, ext) {
    const s = byId[system];
    return !!s && (s.ext.includes(ext) || s.shared.includes(ext));
  }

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

  /** Console d'un fichier, ou null. forced = console imposée par le dossier (ou 'auto'). */
  function detectSystem(name, dirs, forced) {
    const ext = extOf(name);
    if (forced && forced !== 'auto') return accepts(forced, ext) ? forced : null;
    const fromPath = systemFromPath(dirs);
    if (fromPath && accepts(fromPath, ext)) return fromPath;
    const u = uniqueExt.get(ext);
    return u && u.length === 1 ? u[0] : null;
  }

  // Deux jeux de même nom sur la même console : on ajoute ce qui les distingue (USA, Europe, Rev 1…)
  function disambiguate(games) {
    const groups = new Map();
    for (const g of games) {
      const key = `${g.system}|${g.name.toLowerCase()}`;
      if (!groups.has(key)) groups.set(key, []);
      groups.get(key).push(g);
    }
    for (const group of groups.values()) {
      if (group.length < 2) continue;
      for (const g of group) {
        const tags = (g.base.match(/[\(\[][^\)\]]*[\)\]]/g) || []).map((t) => t.slice(1, -1)).filter((t) => t !== '!');
        if (tags.length) g.name = `${g.name} (${tags.join(', ')})`;
      }
    }
  }

  /**
   * @param {Array<{uri, id, name, size, modified, dirs: string[], folder: string}>} files  fichiers du scan natif
   * @param {Object<string,string>} forcedByFolder  uri du dossier -> id de console ou 'auto'
   * @returns {{ games: object[], unknown: number }}
   *   jeu : { id, uri, docId, file, base, name, system, size, modified, folder, localCover? }
   *   localCover = uri d'une image du même nom (à côté, dans covers/, ou covers/<console>/ à la racine)
   */
  function buildLibrary(files, forcedByFolder = {}) {
    const byDir = new Map();
    const images = new Map();
    for (const f of files) {
      const dirKey = `${f.folder}|${f.dirs.join('/').toLowerCase()}`;
      if (!byDir.has(dirKey)) byDir.set(dirKey, []);
      byDir.get(dirKey).push(f);
      const ext = extOf(f.name);
      if (IMAGE_EXT.has(ext)) images.set(`${dirKey}|${baseOf(f.name).toLowerCase()}`, f.uri);
    }

    const games = [];
    let unknown = 0;
    for (const [dirKey, list] of byDir) {
      const exts = new Set(list.map((f) => extOf(f.name)));
      const hasIndex = INDEX_EXT.some((e) => exts.has(e));
      const hasM3u = exts.has('.m3u');
      for (const f of list) {
        const ext = extOf(f.name);
        if (IMAGE_EXT.has(ext)) continue;
        if (hasIndex && TRACK_EXT.has(ext)) continue;
        if (hasM3u && M3U_PARTS.has(ext)) continue;
        const system = detectSystem(f.name, f.dirs, forcedByFolder[f.folder]);
        if (!system) {
          if (ext && !IGNORED_EXT.has(ext)) unknown++;
          continue;
        }
        const base = baseOf(f.name);
        // Wii U décompressé : <jeu>/code/U-King.rpx -> nom du dossier du jeu
        const wiiuDir = ext === '.rpx' && f.dirs.length >= 2 && f.dirs[f.dirs.length - 1].toLowerCase() === 'code' ? f.dirs[f.dirs.length - 2] : null;
        const lookup = wiiuDir || base;
        const b = base.toLowerCase();
        const dirPath = f.dirs.join('/').toLowerCase();
        const rootPath = (f.dirs[0] || '').toLowerCase();
        const coverKeys = [dirKey, `${f.folder}|${dirPath}/covers`, `${f.folder}|${rootPath}/covers`, `${f.folder}|${rootPath}/covers/${system}`];
        let localCover = null;
        for (const k of coverKeys) {
          localCover = images.get(`${k}|${b}`) || null;
          if (localCover) break;
        }
        games.push({
          id: f.uri,
          uri: f.uri,
          docId: f.id,
          file: f.name,
          base,
          lookup,
          name: cleanName(lookup),
          system,
          size: f.size || 0,
          modified: f.modified || 0,
          folder: f.folder,
          ...(localCover && { localCover }),
        });
      }
    }
    disambiguate(games);
    games.sort((a, b) => a.name.localeCompare(b.name, 'fr', { sensitivity: 'base' }));
    return { games, unknown };
  }

  return { SYSTEMS, byId, buildLibrary, detectSystem, systemFromPath, cleanName, extOf, baseOf };
});

// Shop : lit la liste des ROMs d'un serveur (page d'index HTTP ou JSON) et les télécharge dans un dossier de ROMs.
// Formats de serveur reconnus :
//  - listing HTML de dossiers (nginx autoindex, Apache, Caddy browse, `python -m http.server`, IIS...) :
//    on suit les liens vers les sous-dossiers (sans jamais sortir du dossier de départ)
//  - JSON : nginx `autoindex_format json` ([{ name, type, size }]), ou une liste
//    [{ name|file, url|href|path, size?, system? }] / ["chemin/vers/rom.sfc", ...] / { roms|files|games: [...] }
const fs = require('fs');
const path = require('path');
const { Readable, Transform } = require('stream');
const { pipeline } = require('stream/promises');
const { SYSTEMS, byId } = require('./systems');
const { systemFromPath, cleanName } = require('./scanner');

const MAX_DEPTH = 5;
const MAX_PAGES = 400;
// Pistes d'un jeu sur CD : téléchargées avec leur .cue / .gdi, pas affichées seules
const TRACK_EXT = new Set(['.bin', '.img', '.raw', '.wav']);
const INDEX_EXT = new Set(['.cue', '.gdi']);

const uniqueExt = new Map();
const allExt = new Set();
for (const s of SYSTEMS) {
  for (const e of s.ext) {
    if (!uniqueExt.has(e)) uniqueExt.set(e, []);
    uniqueExt.get(e).push(s.id);
    allExt.add(e);
  }
  for (const e of s.shared) allExt.add(e);
}

/** http(s)://user:mdp@hote/... -> URL sans identifiants + en-tête Authorization (fetch refuse les identifiants dans l'URL). */
function parseServerUrl(raw) {
  let text = String(raw || '').trim();
  if (!text) throw new Error('Colle le lien de ton serveur.');
  if (!/^[a-z][a-z0-9+.-]*:\/\//i.test(text)) text = `http://${text}`;
  let u;
  try { u = new URL(text); } catch { throw new Error('Ce lien n\'est pas une adresse valide.'); }
  if (u.protocol !== 'http:' && u.protocol !== 'https:') throw new Error('Seuls les liens http:// et https:// sont acceptés.');
  const headers = { 'User-Agent': 'launcher-rom' };
  if (u.username || u.password) {
    const cred = `${decodeURIComponent(u.username)}:${decodeURIComponent(u.password)}`;
    headers.Authorization = `Basic ${Buffer.from(cred).toString('base64')}`;
    u.username = '';
    u.password = '';
  }
  return { url: u, headers };
}

const decode = (s) => { try { return decodeURIComponent(s); } catch { return s; } };
const htmlDecode = (s) => s
  .replace(/&amp;/g, '&').replace(/&lt;/g, '<').replace(/&gt;/g, '>')
  .replace(/&quot;/g, '"').replace(/&#0*39;|&apos;/g, "'")
  .replace(/&#(\d+);/g, (_m, n) => String.fromCodePoint(+n))
  .replace(/&#x([0-9a-f]+);/gi, (_m, n) => String.fromCodePoint(parseInt(n, 16)));

/** Liens d'une page d'index HTML -> [{ href, size? }] */
function linksFromHtml(html) {
  const out = [];
  const re = /<a\b[^>]*?\bhref\s*=\s*("([^"]*)"|'([^']*)'|([^\s>]+))[^>]*>/gi;
  let m;
  while ((m = re.exec(html))) {
    const href = htmlDecode(m[2] ?? m[3] ?? m[4] ?? '');
    if (!href || href.startsWith('?') || href.startsWith('#') || /^(mailto|javascript):/i.test(href)) continue;
    out.push({ href });
  }
  return out;
}

/** Réponse JSON -> [{ href, size?, system?, dir? }] */
function linksFromJson(data) {
  const list = Array.isArray(data) ? data : (data?.roms || data?.files || data?.games || data?.items || []);
  if (!Array.isArray(list)) return [];
  const out = [];
  for (const it of list) {
    if (typeof it === 'string') { out.push({ href: it.split('/').map(encodeURIComponent).join('/') }); continue; }
    if (!it || typeof it !== 'object') continue;
    const dir = it.type === 'directory' || it.type === 'dir' || it.is_dir === true || it.isDir === true;
    const ref = it.url || it.href || it.path || it.name || it.file;
    if (!ref) continue;
    const href = /^[a-z]+:\/\//i.test(ref) || ref.startsWith('/') ? ref : ref.split('/').map(encodeURIComponent).join('/');
    out.push({
      href: dir && !href.endsWith('/') ? `${href}/` : href,
      dir,
      size: Number.isFinite(+it.size) && it.size !== '' ? +it.size : undefined,
      system: typeof it.system === 'string' ? it.system.toLowerCase() : undefined,
    });
  }
  return out;
}

function guessSystem(segments, ext, hint) {
  if (hint && byId[hint]) return hint;
  const unique = uniqueExt.get(ext);
  if (unique?.length === 1) return unique[0];
  const fromPath = systemFromPath(segments);
  if (fromPath && (byId[fromPath].ext.includes(ext) || byId[fromPath].shared.includes(ext))) return fromPath;
  return unique?.[0] || null;
}

/**
 * Parcourt le serveur et renvoie les ROMs trouvées.
 * @returns {Promise<{ roms: Array<{id, url, file, name, system, size?, dir, parts: Array<{url, file}>}>, pages: number, truncated: boolean }>}
 */
async function listServer(rawUrl, { fetchImpl = fetch, signal } = {}) {
  const { url: start, headers } = parseServerUrl(rawUrl);
  // Dossier de départ : on ne remonte jamais au-dessus
  const isFilePage = !start.pathname.endsWith('/') && /\.[a-z0-9]{2,5}$/i.test(start.pathname) && !/\.(json|html?|php)$/i.test(start.pathname);
  if (isFilePage) throw new Error('Ce lien pointe vers un fichier : colle le lien du dossier qui contient les ROMs.');
  const base = new URL(start.href);
  base.search = '';
  base.hash = '';
  // http://h/roms (sans « / ») est un dossier ; http://h/roms/index.json est une page dans le dossier roms/
  const hasExt = /\.[a-z0-9]{2,5}$/i.test(base.pathname);
  const basePath = base.pathname.endsWith('/') ? base.pathname : hasExt ? base.pathname.replace(/[^/]*$/, '') : `${base.pathname}/`;

  const files = []; // { url, rel, size?, system? }
  const visited = new Set();
  let pages = 0;
  let truncated = false;
  const queue = [{ url: start, depth: 0 }];

  while (queue.length) {
    const { url, depth } = queue.shift();
    const key = url.origin + url.pathname;
    if (visited.has(key)) continue;
    visited.add(key);
    if (pages >= MAX_PAGES) { truncated = true; break; }
    pages++;

    let res;
    try {
      res = await fetchImpl(url.href, { headers, signal, redirect: 'follow' });
    } catch (err) {
      if (pages === 1) throw new Error(`Serveur injoignable (${err.cause?.code || err.message}).`);
      continue;
    }
    if (!res.ok) {
      if (pages === 1) {
        if (res.status === 401 || res.status === 403) throw new Error(`Accès refusé par le serveur (HTTP ${res.status}). S'il demande un mot de passe : http://utilisateur:motdepasse@adresse/`);
        throw new Error(`Le serveur répond HTTP ${res.status}.`);
      }
      continue;
    }
    const pageUrl = new URL(res.url || url.href);
    const type = res.headers.get('content-type') || '';
    const body = await res.text();
    let links;
    if (/json/i.test(type) || /^\s*[[{]/.test(body)) {
      try { links = linksFromJson(JSON.parse(body)); } catch { links = linksFromHtml(body); }
    } else {
      links = linksFromHtml(body);
    }
    // Un lien relatif d'un dossier sans « / » final (http://h/roms) se résout depuis le parent : on corrige
    const dirUrl = new URL(pageUrl.href);
    if (!dirUrl.pathname.endsWith('/') && !/\.[a-z0-9]{2,5}$/i.test(dirUrl.pathname)) dirUrl.pathname += '/';

    for (const link of links) {
      let target;
      try { target = new URL(link.href, dirUrl); } catch { continue; }
      if (target.origin !== base.origin) continue;
      if (!target.pathname.startsWith(basePath)) continue; // lien parent / hors du dossier
      target.hash = '';
      const rel = decode(target.pathname.slice(basePath.length));
      if (!rel) continue;
      if (link.dir || target.pathname.endsWith('/')) {
        target.search = '';
        if (depth < MAX_DEPTH) queue.push({ url: target, depth: depth + 1 });
        else truncated = true;
        continue;
      }
      const ext = path.extname(rel).toLowerCase();
      if (!allExt.has(ext) && !TRACK_EXT.has(ext) && !INDEX_EXT.has(ext)) continue;
      files.push({ url: target.href, rel, size: link.size, system: link.system });
    }
  }

  return { roms: groupRoms(files), pages, truncated };
}

/** Rassemble les .cue/.gdi avec leurs pistes, retire les doublons, devine la console. */
function groupRoms(files) {
  const seen = new Set();
  const uniq = files.filter((f) => !seen.has(f.url) && seen.add(f.url));
  const byDir = new Map();
  for (const f of uniq) {
    const dir = path.posix.dirname(f.rel);
    if (!byDir.has(dir)) byDir.set(dir, []);
    byDir.get(dir).push(f);
  }
  const roms = [];
  for (const [dir, list] of byDir) {
    const segments = dir === '.' ? [] : dir.split('/');
    const indexes = list.filter((f) => INDEX_EXT.has(path.extname(f.rel).toLowerCase()));
    const used = new Set();
    for (const idx of indexes) {
      const ext = path.extname(idx.rel).toLowerCase();
      const stem = path.posix.basename(idx.rel, path.extname(idx.rel)).toLowerCase();
      const tracks = list.filter((f) => f !== idx && TRACK_EXT.has(path.extname(f.rel).toLowerCase())
        && (ext === '.gdi' || indexes.length === 1 || path.posix.basename(f.rel).toLowerCase().startsWith(stem)));
      tracks.forEach((t) => used.add(t));
      used.add(idx);
      roms.push(makeRom(idx, segments, [idx, ...tracks]));
    }
    for (const f of list) {
      if (used.has(f)) continue;
      const ext = path.extname(f.rel).toLowerCase();
      if (!allExt.has(ext)) continue; // piste seule (.wav, .raw...) sans index
      roms.push(makeRom(f, segments, [f]));
    }
  }
  return roms.sort((a, b) => a.name.localeCompare(b.name, 'fr', { sensitivity: 'base' }));
}

function makeRom(main, segments, parts) {
  const file = path.posix.basename(main.rel);
  const ext = path.extname(file).toLowerCase();
  const sizes = parts.map((p) => p.size);
  return {
    id: main.url,
    url: main.url,
    file,
    name: cleanName(path.basename(file, path.extname(file))),
    system: guessSystem(segments, ext, main.system),
    dir: segments.join('/'),
    size: sizes.every((s) => Number.isFinite(s)) ? sizes.reduce((a, b) => a + b, 0) : undefined,
    parts: parts.map((p) => ({ url: p.url, file: path.posix.basename(p.rel) })),
  };
}

/** Nom de fichier sûr pour Windows (le nom vient du serveur). */
function safeFileName(name) {
  const cleaned = String(name).replace(/[<>:"/\\|?*\x00-\x1f]/g, '_').replace(/[. ]+$/, '').trim();
  if (!cleaned || /^(con|prn|aux|nul|com\d|lpt\d)(\.|$)/i.test(cleaned)) return `_${cleaned || 'rom'}`;
  return cleaned;
}

/**
 * Télécharge une ROM (et ses pistes) dans destDir. Écrit dans des .part puis renomme : un téléchargement
 * coupé ne laisse jamais un jeu à moitié dans la bibliothèque.
 * @returns {Promise<{ path: string, skipped: boolean }>} chemin du fichier principal
 */
async function downloadRom(rom, destDir, { serverUrl, onProgress = () => {}, fetchImpl = fetch, signal } = {}) {
  const { url: base, headers } = parseServerUrl(serverUrl || rom.url);
  // Plusieurs fichiers (CD) : rangés ensemble dans un sous-dossier au nom du jeu
  const dir = rom.parts.length > 1 ? path.join(destDir, safeFileName(path.basename(rom.file, path.extname(rom.file)))) : destDir;
  const mainPath = path.join(dir, safeFileName(rom.file));
  if (fs.existsSync(mainPath)) return { path: mainPath, skipped: true };
  fs.mkdirSync(dir, { recursive: true });

  const known = rom.size || 0;
  let total = known;
  let done = 0;
  const written = [];
  try {
    for (const part of rom.parts) {
      const u = new URL(part.url);
      if (u.origin !== base.origin) throw new Error('Lien de téléchargement hors du serveur.');
      const target = path.join(dir, safeFileName(part.file));
      if (fs.existsSync(target)) continue;
      const res = await fetchImpl(u.href, { headers, signal, redirect: 'follow' });
      if (!res.ok || !res.body) throw new Error(`${part.file} : HTTP ${res.status}`);
      const len = +res.headers.get('content-length') || 0;
      if (!known) total += len;
      const tmp = `${target}.part`;
      written.push(tmp);
      let last = 0;
      const counter = new Transform({
        transform(chunk, _enc, cb) {
          done += chunk.length;
          const now = Date.now();
          if (now - last > 200) {
            last = now;
            onProgress({ done, total, pct: total ? Math.min(100, Math.round((done / total) * 100)) : null });
          }
          cb(null, chunk);
        },
      });
      await pipeline(Readable.fromWeb(res.body), counter, fs.createWriteStream(tmp));
      fs.renameSync(tmp, target);
      written.pop();
      written.push(target);
    }
  } catch (err) {
    for (const f of written) { try { fs.rmSync(f, { force: true }); } catch { /* déjà parti */ } }
    if (rom.parts.length > 1) { try { fs.rmdirSync(dir); } catch { /* pas vide ou déjà parti */ } }
    throw err;
  }
  onProgress({ done, total: total || done, pct: 100 });
  return { path: mainPath, skipped: false };
}

/**
 * Dossier où ranger une ROM : un dossier de ROMs réglé sur cette console, sinon <premier dossier « auto »>/<console>.
 * Renvoie null s'il n'y a aucun dossier de ROMs utilisable.
 */
function destinationFor(romFolders, system) {
  const exact = romFolders.find((f) => f.system === system);
  if (exact) return exact.path;
  const auto = romFolders.find((f) => !f.system || f.system === 'auto');
  if (!auto) return null;
  return system ? path.join(auto.path, system) : auto.path;
}

module.exports = { listServer, downloadRom, destinationFor, parseServerUrl, linksFromHtml, linksFromJson, groupRoms, safeFileName };

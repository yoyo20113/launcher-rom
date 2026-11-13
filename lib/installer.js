// Téléchargement et installation des émulateurs depuis leurs sources officielles.
// Seuls les émulateurs (logiciels libres) sont fournis : BIOS, clés et jeux restent à toi.
const fs = require('fs');
const path = require('path');
const { spawn } = require('child_process');
const { Readable, Transform } = require('stream');
const { pipeline } = require('stream/promises');
const { detectEmulators } = require('./emulators');

const UA = { 'User-Agent': 'launcher-rom', Accept: 'application/vnd.github+json' };

// Cœurs RetroArch installés avec RetroArch
const RETROARCH_CORES = ['mesen', 'snes9x', 'mupen64plus_next', 'gambatte', 'mgba', 'genesis_plus_gx', 'fbneo'];

const CATALOG = [
  {
    id: 'retroarch', name: 'RetroArch', size: '~90 Mo',
    systems: ['nes', 'snes', 'n64', 'gb', 'gbc', 'gba', 'megadrive', 'mastersystem', 'gamegear', 'arcade'],
    source: { type: 'retroarch' },
    note: 'Un seul programme pour toutes les consoles rétro. Installé avec les cœurs : ' + RETROARCH_CORES.join(', ') + '.',
  },
  {
    id: 'duckstation', name: 'DuckStation', size: '~40 Mo', systems: ['ps1'],
    source: { type: 'github', repo: 'stenzek/duckstation', asset: /^duckstation-windows-x64-release\.zip$/ },
    portable: { files: ['portable.txt'] },
    bios: 'BIOS PS1 requis (ex : scph5502.bin), à copier dans le dossier « bios » de DuckStation.',
  },
  {
    id: 'pcsx2', name: 'PCSX2', size: '~30 Mo', systems: ['ps2'],
    source: { type: 'github', repo: 'PCSX2/pcsx2', asset: /^pcsx2-v[\d.]+-windows-x64-Qt\.7z$/ },
    portable: { files: ['portable.ini'] },
    bios: 'BIOS PS2 requis, à copier dans le dossier « bios » de PCSX2.',
  },
  {
    id: 'dolphin', name: 'Dolphin', size: '~25 Mo', systems: ['gamecube', 'wii'],
    source: { type: 'dolphin' },
    portable: { files: ['portable.txt'] },
  },
  {
    id: 'ppsspp', name: 'PPSSPP', size: '~30 Mo', systems: ['psp'],
    source: { type: 'github', repo: 'hrydgard/ppsspp', asset: /^PPSSPP-v[\d.]+-Windows-x64\.zip$/ },
  },
  {
    id: 'melonds', name: 'melonDS', size: '~15 Mo', systems: ['nds'],
    source: { type: 'github', repo: 'melonDS-emu/melonDS', asset: /^melonDS-[\d.]+-windows-x86_64\.zip$/ },
  },
  {
    id: 'azahar', name: 'Azahar', size: '~30 Mo', systems: ['3ds'],
    source: { type: 'github', repo: 'azahar-emu/azahar', asset: /^azahar-windows-msvc-[\d.]+\.zip$/ },
    portable: { dirs: ['user'] },
    bios: 'Les jeux doivent être déchiffrés.',
  },
  {
    id: 'cemu', name: 'Cemu', size: '~15 Mo', systems: ['wiiu'],
    source: { type: 'github', repo: 'cemu-project/Cemu', asset: /^cemu-[\d.]+-windows-x64\.zip$/ },
    portable: { dirs: ['portable'] },
    bios: 'Les jeux chiffrés nécessitent les clés de ta console (keys.txt).',
  },
  {
    id: 'flycast', name: 'Flycast', size: '~15 Mo', systems: ['dreamcast'],
    source: { type: 'github', repo: 'flyinghead/flycast', asset: /^flycast-win64-[\d.]+\.zip$/ },
    bios: 'Certains jeux demandent le BIOS Dreamcast (dc_boot.bin).',
  },
];

const byId = Object.fromEntries(CATALOG.map((c) => [c.id, c]));

async function getJson(url) {
  const r = await fetch(url, { headers: UA });
  if (!r.ok) throw new Error(`${url} → HTTP ${r.status}`);
  return r.json();
}

/** Renvoie [{ url, name }], version pour un élément du catalogue. */
async function resolveDownloads(entry) {
  const src = entry.source;
  if (src.type === 'github') {
    const rel = await getJson(`https://api.github.com/repos/${src.repo}/releases/latest`);
    const asset = rel.assets.find((a) => src.asset.test(a.name));
    if (!asset) throw new Error(`Aucune version Windows trouvée pour ${entry.name} (${rel.tag_name}).`);
    // Certaines versions "roulantes" (DuckStation : tag "latest") gardent le même tag à chaque build :
    // on affiche alors la date, et on compare l'identifiant du fichier publié.
    const rolling = !/\d/.test(rel.tag_name);
    const version = rolling ? (asset.updated_at || rel.published_at || '').slice(0, 10) : rel.tag_name;
    return { version, build: `${rel.tag_name}#${asset.id}`, files: [{ url: asset.browser_download_url, name: asset.name }] };
  }
  if (src.type === 'dolphin') {
    const rel = await getJson('https://dolphin-emu.org/update/latest/beta');
    const art = rel.artifacts.find((a) => /windows x64/i.test(a.system)) || rel.artifacts.find((a) => /-x64\.7z$/.test(a.url));
    if (!art) throw new Error('Version Windows de Dolphin introuvable.');
    return { version: rel.shortrev, build: rel.hash || rel.shortrev, files: [{ url: art.url, name: path.basename(art.url) }] };
  }
  if (src.type === 'retroarch') {
    const rel = await getJson('https://api.github.com/repos/libretro/RetroArch/releases/latest');
    const v = rel.tag_name.replace(/^v/, '');
    const files = [{ url: `https://buildbot.libretro.com/stable/${v}/windows/x86_64/RetroArch.7z`, name: 'RetroArch.7z' }];
    for (const c of RETROARCH_CORES) {
      files.push({ url: `https://buildbot.libretro.com/nightly/windows/x86_64/latest/${c}_libretro.dll.zip`, name: `${c}_libretro.dll.zip`, core: true });
    }
    return { version: rel.tag_name, build: rel.tag_name, files };
  }
  throw new Error('Source inconnue');
}

/** Dernière version disponible, sans rien télécharger : { version, build }. */
async function latestVersion(id) {
  const entry = byId[id];
  if (!entry) throw new Error(`Émulateur inconnu : ${id}`);
  const { version, build } = await resolveDownloads(entry);
  return { version, build };
}

/**
 * Compare une installation à la dernière version.
 * Les installations faites avant l'ajout de "build" sont comparées par numéro de version.
 */
function isUpToDate(installed, latest) {
  if (!installed || !latest) return false;
  if (installed.build) return installed.build === latest.build;
  return installed.version === latest.version && /\d/.test(installed.version);
}

// Télécharge dans un fichier temporaire unique (.part), vérifie la taille, puis renomme.
// Deux téléchargements ne peuvent donc jamais écrire dans le même fichier.
async function downloadOnce(url, dest, onProgress) {
  const r = await fetch(url, { headers: { 'User-Agent': UA['User-Agent'] }, redirect: 'follow' });
  if (!r.ok) throw new Error(`Téléchargement impossible (${r.status}) : ${url}`);
  const total = Number(r.headers.get('content-length')) || 0;
  const part = `${dest}.${process.pid}.${Date.now()}.part`;
  let done = 0;
  const counter = new Transform({
    transform(chunk, _enc, cb) {
      done += chunk.length;
      onProgress(done, total);
      cb(null, chunk);
    },
  });
  try {
    await pipeline(Readable.fromWeb(r.body), counter, fs.createWriteStream(part));
    const size = fs.statSync(part).size;
    if (total && size !== total) throw new Error(`Téléchargement incomplet (${size} / ${total} octets)`);
    fs.renameSync(part, dest);
  } catch (e) {
    fs.rmSync(part, { force: true });
    throw e;
  }
}

/** Télécharge puis extrait, avec jusqu'à 3 essais si l'archive arrive abîmée. */
async function downloadAndExtract(url, archive, destDir, onProgress, onExtract = () => {}) {
  let lastErr;
  for (let attempt = 1; attempt <= 3; attempt++) {
    try {
      await downloadOnce(url, archive, onProgress);
      onExtract();
      await extract(archive, destDir);
      return;
    } catch (e) {
      lastErr = e;
      console.warn(`Essai ${attempt}/3 échoué pour ${url} : ${e.message}`);
    } finally {
      fs.rmSync(archive, { force: true });
    }
  }
  throw lastErr;
}

function sevenZipPath() {
  // En version empaquetée, 7za.exe est sorti de l'archive asar
  return require('7zip-bin').path7za.replace('app.asar', 'app.asar.unpacked');
}

function extract(archive, destDir) {
  fs.mkdirSync(destDir, { recursive: true });
  return new Promise((resolve, reject) => {
    const p = spawn(sevenZipPath(), ['x', '-y', `-o${destDir}`, archive], { windowsHide: true });
    let err = '';
    p.stderr.on('data', (d) => (err += d));
    p.on('error', reject);
    p.on('close', (code) => (code === 0 ? resolve() : reject(new Error(`Extraction échouée (${code}) : ${err.trim()}`))));
  });
}

function findFile(root, name, depth = 4) {
  const target = name.toLowerCase();
  const walk = (dir, d) => {
    let entries;
    try { entries = fs.readdirSync(dir, { withFileTypes: true }); } catch { return null; }
    for (const e of entries) if (e.isFile() && e.name.toLowerCase() === target) return path.join(dir, e.name);
    if (d >= depth) return null;
    for (const e of entries) {
      if (e.isDirectory()) {
        const hit = walk(path.join(dir, e.name), d + 1);
        if (hit) return hit;
      }
    }
    return null;
  };
  return walk(root, 0);
}

/**
 * Installe (ou met à jour) un émulateur dans <installRoot>/<id>.
 * Une mise à jour écrase les fichiers du programme mais garde tes réglages et sauvegardes.
 * @returns {{ version, dir, emulators }} émulateurs détectés, prêts à être ajoutés à la config
 */
async function install(id, installRoot, onProgress = () => {}) {
  const entry = byId[id];
  if (!entry) throw new Error(`Émulateur inconnu : ${id}`);
  const dir = path.join(installRoot, id);
  const tmp = path.join(installRoot, '_telechargements');
  fs.mkdirSync(tmp, { recursive: true });

  onProgress({ phase: 'Recherche de la dernière version…', pct: 0 });
  const { version, build, files } = await resolveDownloads(entry);

  const main = files.filter((f) => !f.core);
  const cores = files.filter((f) => f.core);
  const steps = main.length + cores.length;
  let step = 0;

  const uniq = (name) => path.join(tmp, `${process.pid}-${Date.now()}-${name}`);
  for (const f of main) {
    const archive = uniq(f.name);
    await downloadAndExtract(
      f.url, archive, dir,
      (done, total) => onProgress({ phase: `Téléchargement de ${entry.name} ${version}`, pct: total ? ((step + (done / total) * 0.9) / steps) * 100 : null, done, total }),
      () => onProgress({ phase: 'Extraction…', pct: ((step + 0.9) / steps) * 100 }));
    step++;
  }

  if (cores.length) {
    const exe = findFile(dir, 'retroarch.exe');
    if (!exe) throw new Error('retroarch.exe introuvable après extraction.');
    const coresDir = path.join(path.dirname(exe), 'cores');
    for (const f of cores) {
      onProgress({ phase: `Cœur ${f.name.replace('_libretro.dll.zip', '')}`, pct: (step / steps) * 100 });
      const archive = uniq(f.name);
      try {
        await downloadAndExtract(f.url, archive, coresDir, () => {});
      } catch (e) {
        console.warn(`Cœur ignoré (${f.name}) : ${e.message}`);
      }
      step++;
    }
  }

  // Mode portable : réglages et sauvegardes rangés à côté de l'émulateur
  const emulators = detectEmulators(dir);
  for (const exeDir of new Set(emulators.map((e) => path.dirname(e.exe)))) {
    for (const f of entry.portable?.files || []) {
      const p = path.join(exeDir, f);
      if (!fs.existsSync(p)) fs.writeFileSync(p, '');
    }
    for (const d of entry.portable?.dirs || []) fs.mkdirSync(path.join(exeDir, d), { recursive: true });
  }

  onProgress({ phase: 'Terminé', pct: 100 });
  return { version, build, dir, emulators };
}

function catalogForUi() {
  return CATALOG.map(({ id, name, size, systems, note, bios }) => ({ id, name, size, systems, note, bios }));
}

module.exports = { CATALOG, catalogForUi, install, resolveDownloads, latestVersion, isUpToDate };

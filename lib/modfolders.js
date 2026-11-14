// Mods en dossier (romfs / exefs / cheats) : copiés là où l'émulateur les cherche pour ce jeu.
//
//  - Yuzu et forks : <user>/load/<ID du jeu>/<nom du mod>/
//  - Ryujinx       : <données>/mods/contents/<ID du jeu>/<nom du mod>/
//  - Azahar / Citra : <user>/load/mods/<ID du jeu>/ (un seul dossier par jeu : les mods s'y mélangent)
// Désactiver un mod retire exactement les fichiers qu'il a copiés.
const fs = require('fs');
const path = require('path');
const { profileForExe } = require('./profiles');
const { yuzuData, ryujinxData, azaharData, switchTitleIds, ctrTitleId } = require('./savefolder');

const PARTS = ['romfs', 'exefs', 'cheats', 'plugins'];
const TARGETS = {
  'Yuzu (fork)'(emu, rom) {
    const { data } = yuzuData(emu);
    const id = switchTitleIds(rom, path.join(data, 'keys', 'prod.keys'))[0];
    if (!id) throw new Error("Impossible de lire l'identifiant de ce jeu Switch (renseigne prod.keys dans l'émulateur, ou mets l'identifiant [0100…] dans le nom du fichier).");
    return { dir: path.join(data, 'load', id), perMod: true };
  },
  Ryujinx(emu, rom) {
    const data = ryujinxData(emu);
    const id = switchTitleIds(rom, path.join(data, 'system', 'prod.keys'))[0];
    if (!id) throw new Error("Impossible de lire l'identifiant de ce jeu Switch (renseigne prod.keys dans l'émulateur, ou mets l'identifiant [0100…] dans le nom du fichier).");
    return { dir: path.join(data, 'mods', 'contents', id.toLowerCase()), perMod: true };
  },
  'Azahar / Citra'(emu, rom) {
    const { data } = azaharData(emu);
    let id = null;
    try { id = ctrTitleId(rom); } catch {}
    if (!id) throw new Error("Impossible de lire l'identifiant de ce jeu 3DS (il doit être déchiffré : .3ds, .cci ou .cxi).");
    return { dir: path.join(data, 'load', 'mods', id.toUpperCase()), perMod: false };
  },
};

const nameOf = (emu) => profileForExe(emu?.exe)?.name;
/** L'émulateur sait-il recevoir des mods en dossier ? */
const supports = (emu) => !!TARGETS[nameOf(emu)];

/** Dossier d'un mod qui contient romfs / exefs / cheats (le plus proche de la racine), ou null. */
function findRoot(dir, depth = 4) {
  let entries;
  try { entries = fs.readdirSync(dir, { withFileTypes: true }); } catch { return null; }
  const dirs = entries.filter((e) => e.isDirectory());
  if (dirs.some((e) => PARTS.includes(e.name.toLowerCase()))) return dir;
  if (depth <= 0) return null;
  for (const e of dirs) {
    const r = findRoot(path.join(dir, e.name), depth - 1);
    if (r) return r;
  }
  return null;
}

const safe = (name) => String(name).replace(/[<>:"/\\|?*\x00-\x1f]/g, '_').trim().replace(/[. ]+$/, '') || 'mod';

function listFiles(root, rel = '') {
  return fs.readdirSync(path.join(root, rel), { withFileTypes: true }).flatMap((e) => {
    const r = path.join(rel, e.name);
    return e.isDirectory() ? listFiles(root, r) : [r];
  });
}

/**
 * Copie le mod (dossier `root`) chez l'émulateur. Renvoie { emulator, dir, files } : les fichiers copiés,
 * à repasser à uninstall(). Les fichiers déjà présents (d'un autre mod) sont remplacés.
 */
function install(emu, rom, modName, root) {
  const t = TARGETS[nameOf(emu)];
  if (!t) throw new Error(`${emu?.name || 'Cet émulateur'} ne sait pas encore recevoir les mods en dossier.`);
  const target = t(emu, rom);
  const base = target.perMod ? path.join(target.dir, safe(modName)) : target.dir;
  const files = [];
  try {
    for (const rel of listFiles(root)) {
      const to = path.join(base, rel);
      fs.mkdirSync(path.dirname(to), { recursive: true });
      fs.copyFileSync(path.join(root, rel), to);
      files.push(to);
    }
  } catch (e) {
    uninstall({ files, dir: target.dir });
    throw e;
  }
  return { emulator: emu.name, dir: target.dir, files };
}

/** Retire les fichiers copiés par install() et les dossiers laissés vides. */
function uninstall(installed) {
  if (!installed) return;
  const stop = path.resolve(path.dirname(installed.dir)).toLowerCase();
  for (const f of installed.files || []) {
    fs.rmSync(f, { force: true });
    for (let d = path.dirname(f); path.resolve(d).toLowerCase() !== stop && path.resolve(d).toLowerCase().startsWith(stop); d = path.dirname(d)) {
      try { fs.rmdirSync(d); } catch { break; } // pas vide : on s'arrête
    }
  }
}

module.exports = { supports, install, uninstall, findRoot, safe, TARGETS };

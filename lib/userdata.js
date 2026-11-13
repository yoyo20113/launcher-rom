// Import des réglages et sauvegardes d'un émulateur vers un autre (ex. ton ancien Dolphin -> celui du launcher).
// Prévisualisation d'abord ; rien n'est écrasé sans accord, et tout fichier remplacé est sauvegardé.
//
// Pour chaque émulateur : `root(dossier de l'exécutable)` est l'endroit où il range ses données en mode
// portable (celui des installations du launcher), `standard()` les emplacements des installations
// classiques, `items` ce qu'on importe (réglages, cartes mémoire, sauvegardes).
// Les BIOS et clés ne sont pas concernés : voir l'onglet « BIOS & clés ».
const fs = require('fs');
const os = require('os');
const path = require('path');
const { profileForExe } = require('./profiles');

const appdata = () => process.env.APPDATA || path.join(os.homedir(), 'AppData', 'Roaming');
const docs = () => path.join(os.homedir(), 'Documents');
const same = (a, b) => path.resolve(a).toLowerCase() === path.resolve(b).toLowerCase();

const SPECS = {
  Dolphin: { root: (d) => path.join(d, 'User'), standard: () => [path.join(appdata(), 'Dolphin Emulator'), path.join(docs(), 'Dolphin Emulator')],
    items: ['Config', 'GC', 'Wii', 'StateSaves'] },
  PCSX2: { root: (d) => d, standard: () => [path.join(docs(), 'PCSX2')],
    items: ['inis', 'memcards', 'sstates', 'gamesettings', 'cheats', 'patches'] },
  DuckStation: { root: (d) => d, standard: () => [path.join(docs(), 'DuckStation')],
    items: ['settings.ini', 'memcards', 'savestates', 'gamesettings'] },
  PPSSPP: { root: (d) => path.join(d, 'memstick'), standard: () => [path.join(docs(), 'PPSSPP')],
    items: ['PSP/SYSTEM', 'PSP/SAVEDATA', 'PSP/PPSSPP_STATE'] },
  melonDS: { root: (d) => d, standard: () => [path.join(appdata(), 'melonDS')], items: ['melonDS.ini'] },
  'Azahar / Citra': { root: (d) => path.join(d, 'user'), standard: () => ['Azahar', 'Citra', 'Lime3DS'].map((n) => path.join(appdata(), n)),
    items: ['config', 'sdmc', 'nand'] },
  Cemu: { root: (d) => (fs.existsSync(path.join(d, 'portable')) ? path.join(d, 'portable') : d), standard: () => [path.join(appdata(), 'Cemu')],
    items: ['settings.xml', 'controllerProfiles', 'mlc01/usr/save'] },
  Flycast: { root: (d) => d, standard: () => [], items: ['emu.cfg'] },
  RetroArch: { root: (d) => d, standard: () => [path.join(appdata(), 'RetroArch')],
    items: ['retroarch.cfg', 'config', 'saves', 'states'] },
};

/** Émulateurs pour lesquels l'import est disponible */
const canImport = (emu) => !!SPECS[profileForExe(emu?.exe)?.name];

/** Fichiers d'un élément (fichier ou dossier) : [{ rel, abs, size }] */
function filesOf(abs) {
  const st = fs.statSync(abs);
  if (st.isFile()) return [{ rel: '', abs, size: st.size }];
  const out = [];
  const walk = (dir, rel) => {
    for (const e of fs.readdirSync(dir, { withFileTypes: true })) {
      const a = path.join(dir, e.name);
      if (e.isDirectory()) walk(a, path.join(rel, e.name));
      else if (e.isFile()) out.push({ rel: path.join(rel, e.name), abs: a, size: fs.statSync(a).size });
    }
  };
  walk(abs, '');
  return out;
}

const sameContent = (a, b) => {
  const sa = fs.statSync(a).size;
  if (sa !== fs.statSync(b).size) return false;
  if (sa > 32 * 1024 * 1024) return true; // gros fichier : même taille = considéré identique
  return fs.readFileSync(a).equals(fs.readFileSync(b));
};

/**
 * Compare la source et la destination.
 * @param {{name, exe}} target   émulateur installé qui reçoit les réglages
 * @param {string} sourceDir     dossier de l'autre émulateur (celui de son exécutable)
 * @returns {{ ok, error?, srcRoot, destRoot, items: [{ id, label, files: {new, same, diff, bytes} }] }}
 */
function planImport(target, sourceDir) {
  const spec = SPECS[profileForExe(target?.exe)?.name];
  if (!spec) return { ok: false, error: `Pas d'import de réglages pour ${target?.name || 'cet émulateur'}.` };
  if (!sourceDir || !fs.existsSync(sourceDir)) return { ok: false, error: 'Dossier source introuvable.' };
  const destRoot = spec.root(path.dirname(target.exe));
  const candidates = [spec.root(sourceDir), sourceDir, ...spec.standard()]
    .filter((c, i, a) => a.findIndex((x) => same(x, c)) === i && !same(c, destRoot));
  const itemsAt = (root) => spec.items.filter((rel) => fs.existsSync(path.join(root, ...rel.split('/'))));
  const srcRoot = candidates.find((c) => fs.existsSync(c) && itemsAt(c).length);
  if (!srcRoot) return { ok: false, error: `Aucun réglage ni sauvegarde trouvé (cherché dans : ${candidates.join(' ; ')}).` };

  const items = itemsAt(srcRoot).map((rel) => {
    const src = path.join(srcRoot, ...rel.split('/'));
    const dest = path.join(destRoot, ...rel.split('/'));
    const files = { new: 0, same: 0, diff: 0, bytes: 0 };
    for (const f of filesOf(src)) {
      const to = path.join(dest, f.rel);
      if (!fs.existsSync(to)) { files.new++; files.bytes += f.size; } else if (sameContent(f.abs, to)) files.same++; else { files.diff++; files.bytes += f.size; }
    }
    return { id: rel, label: rel, files };
  });
  return { ok: true, srcRoot, destRoot, items };
}

/**
 * Copie les éléments choisis. Un fichier déjà présent et différent n'est remplacé que si son élément
 * est dans `replaceIds` ; l'ancien est alors gardé à côté en « .bak-launcher ».
 * @returns {{ copied, replaced, skipped, failed: [{ file, error }] }}
 */
function applyImport(target, sourceDir, { ids = [], replaceIds = [] } = {}) {
  const plan = planImport(target, sourceDir);
  if (!plan.ok) return plan;
  const res = { ok: true, copied: 0, replaced: 0, skipped: 0, failed: [] };
  const stamp = new Date().toISOString().replace(/[:.]/g, '-');
  for (const item of plan.items) {
    if (!ids.includes(item.id)) continue;
    const replace = replaceIds.includes(item.id);
    const src = path.join(plan.srcRoot, ...item.id.split('/'));
    const dest = path.join(plan.destRoot, ...item.id.split('/'));
    for (const f of filesOf(src)) {
      const to = path.join(dest, f.rel);
      try {
        if (fs.existsSync(to)) {
          if (sameContent(f.abs, to)) { res.skipped++; continue; }
          if (!replace) { res.skipped++; continue; }
          fs.copyFileSync(to, `${to}.${stamp}.bak-launcher`);
          fs.copyFileSync(f.abs, to);
          res.replaced++;
        } else {
          fs.mkdirSync(path.dirname(to), { recursive: true });
          fs.copyFileSync(f.abs, to, fs.constants.COPYFILE_EXCL);
          res.copied++;
        }
      } catch (err) {
        res.failed.push({ file: to, error: err.message });
      }
    }
  }
  return res;
}

module.exports = { planImport, applyImport, canImport, SPECS };

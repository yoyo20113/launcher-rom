// Fichiers complémentaires (BIOS, clés, firmware) : on donne un dossier, chaque fichier reconnu
// est copié au bon endroit de l'émulateur qui en a besoin.
// Ces fichiers viennent de TA console : ils ne sont pas fournis par le launcher.
const fs = require('fs');
const os = require('os');
const path = require('path');
const { PROFILES } = require('./profiles');
const locations = require('./locations');

const MB = 1024 * 1024;
const MAX_DEPTH = 4;

// Chaque règle : quel fichier (match), pour quel émulateur (profile = nom d'un profil),
// et où le ranger (dest).
// `dest(data, exeDir)` reçoit le dossier de données de l'émulateur (portable ou standard, voir
// ./locations.js) et le dossier de son exécutable, et renvoie le dossier de destination.
const RULES = [
  { id: 'ps1-bios', label: 'BIOS PlayStation', profile: 'DuckStation',
    match: (n, size) => size === 512 * 1024 && /^(scph\d+|psx|ps-?\d|ps1|psone)/i.test(n) && /\.bin$/i.test(n),
    dest: (data) => path.join(data, 'bios'),
    why: 'obligatoire pour lancer les jeux PS1' },
  { id: 'ps2-bios', label: 'BIOS PlayStation 2', profile: 'PCSX2',
    match: (n, size) => (/^scph\d+.*\.bin$/i.test(n) && size >= 3.5 * MB) || /\.(rom1|rom2|erom|nvm|mec)$/i.test(n),
    dest: (data) => path.join(data, 'bios'),
    required: (n, size) => /^scph\d+.*\.bin$/i.test(n) && size >= 3.5 * MB,
    why: 'obligatoire pour lancer les jeux PS2' },
  { id: 'wiiu-keys', label: 'Clés Wii U', profile: 'Cemu',
    match: (n) => /^keys\.txt$/i.test(n),
    dest: (data) => data,
    why: 'nécessaire pour les jeux Wii U chiffrés' },
  { id: '3ds-keys', label: 'Clés / fichiers système 3DS', profile: 'Azahar / Citra',
    match: (n) => /^(aes_keys\.txt|seeddb\.bin|boot9\.bin|sector0x58\.bin)$/i.test(n),
    dest: (data) => path.join(data, 'sysdata'),
    required: (n) => /^aes_keys\.txt$/i.test(n),
    why: 'nécessaire pour les jeux chiffrés et le déchiffreur' },
  { id: 'dc-bios', label: 'BIOS Dreamcast', profile: 'Flycast',
    match: (n) => /^dc_(boot|flash)\.bin$/i.test(n),
    dest: (data) => path.join(data, 'data'),
    required: (n) => /^dc_boot\.bin$/i.test(n),
    why: 'demandé par certains jeux' },
  { id: 'switch-keys-ryujinx', label: 'Clés Switch', profile: 'Ryujinx',
    match: (n) => /^(prod|title)\.keys$/i.test(n),
    dest: (data) => path.join(data, 'system'),
    required: (n) => /^prod\.keys$/i.test(n),
    why: 'obligatoire pour lancer les jeux Switch' },
  { id: 'switch-keys-yuzu', label: 'Clés Switch', profile: 'Yuzu (fork)',
    match: (n) => /^(prod|title)\.keys$/i.test(n),
    dest: (data) => path.join(data, 'keys'),
    required: (n) => /^prod\.keys$/i.test(n),
    why: 'obligatoire pour lancer les jeux Switch' },
  // BIOS / firmware de la DS : melonDS marche sans (BIOS libre), mais certains jeux et la DSi en ont besoin
  { id: 'nds-bios', label: 'BIOS / firmware Nintendo DS', profile: 'melonDS', noWarn: true,
    match: (n) => /^(bios7|bios9|firmware|dsi_bios7|dsi_bios9|dsi_firmware|dsi_nand)\.bin$/i.test(n),
    // Pas dans le dossier de données : melonDS cherche ses BIOS là où ses réglages le disent (par défaut, à côté de lui)
    dest: (_data, exeDir) => exeDir,
    why: 'recommandé : sans eux, melonDS utilise un BIOS libre (certains jeux ne marchent pas)' },
  // Firmware Switch : un .zip « Firmware xx.x.x » ou un dossier de fichiers .nca
  { id: 'switch-firmware-yuzu', label: 'Firmware Switch', profile: 'Yuzu (fork)', firmware: true,
    dest: (data) => path.join(data, 'nand', 'system', 'Contents', 'registered'),
    why: 'obligatoire pour la plupart des jeux Switch' },
  { id: 'switch-firmware-ryujinx', label: 'Firmware Switch', profile: 'Ryujinx', firmware: true, manual: true,
    dest: (data) => path.join(data, 'bis', 'system', 'Contents', 'registered'),
    why: 'obligatoire pour la plupart des jeux Switch',
    how: 'À installer depuis Ryujinx : menu Outils → Installer le firmware (choisis le .zip)' },
];

const NCA_MIN = 50; // un vrai firmware Switch contient plus de 200 fichiers .nca

const profileByName = Object.fromEntries(PROFILES.map((p) => [p.name, p]));

/** Dossier où ranger les fichiers d'une règle pour cet émulateur. */
function destOf(rule, emu, loc) {
  const exeDir = path.dirname(emu.exe);
  return rule.dest(loc.dataDir(emu)?.dir || exeDir, exeDir);
}

/** Fichiers du dossier (récursif, profondeur limitée) : [{ path, name, size }] */
function listFiles(root) {
  const out = [];
  const walk = (dir, depth) => {
    let entries;
    try { entries = fs.readdirSync(dir, { withFileTypes: true }); } catch { return; }
    for (const e of entries) {
      const full = path.join(dir, e.name);
      if (e.isFile()) {
        try { out.push({ path: full, name: e.name, size: fs.statSync(full).size }); } catch { /* illisible */ }
      } else if (e.isDirectory() && depth < MAX_DEPTH) walk(full, depth + 1);
    }
  };
  walk(root, 0);
  return out;
}

/** Fichiers .nca d'un dossier (récursif) */
function listNca(root, depth = 0) {
  const out = [];
  let entries;
  try { entries = fs.readdirSync(root, { withFileTypes: true }); } catch { return out; }
  for (const e of entries) {
    const full = path.join(root, e.name);
    if (e.isFile() && /\.nca$/i.test(e.name)) out.push(full);
    else if (e.isDirectory() && depth < 6) out.push(...listNca(full, depth + 1));
  }
  return out;
}

/** Firmware Switch présents dans la liste de fichiers : un .zip « firmware » ou un dossier de .nca */
function firmwareSources(files) {
  const out = files.filter((f) => /firmware/i.test(f.name) && /\.zip$/i.test(f.name)).map((f) => ({ path: f.path, name: f.name, kind: 'zip' }));
  const perDir = new Map();
  for (const f of files) if (/\.nca$/i.test(f.name)) perDir.set(path.dirname(f.path), (perDir.get(path.dirname(f.path)) || 0) + 1);
  for (const [dir, n] of perDir) if (n >= NCA_MIN) out.push({ path: dir, name: path.basename(dir), kind: 'dir' });
  return out;
}

/**
 * Analyse un dossier : pour chaque fichier reconnu, l'émulateur visé et la destination.
 * @param {string} folder
 * @param {Array<{id,name,exe}>} emulators  émulateurs de la config
 * @param {{locations?}} [opts]  emplacements (./locations.js) ; les tests y passent leurs dossiers système
 * @returns {Array<{ src, name, rule, label, emulator?, dest?, status }>}
 *   status : 'new' | 'same' (déjà là, identique) | 'exists' (déjà là, différent : jamais écrasé) | 'no-emulator'
 */
function planExtras(folder, emulators, { locations: loc = locations } = {}) {
  const items = [];
  const files = listFiles(folder);
  for (const f of files) {
    for (const rule of RULES) {
      if (rule.firmware || !rule.match(f.name, f.size)) continue;
      const prof = profileByName[rule.profile];
      const emus = emulators.filter((e) => e.exe && prof.exe.test(path.basename(e.exe)));
      if (!emus.length) {
        items.push({ src: f.path, name: f.name, rule: rule.id, label: rule.label, wanted: rule.profile, status: 'no-emulator' });
        continue;
      }
      const seen = new Set();
      for (const emu of emus) {
        const dest = path.join(destOf(rule, emu, loc), f.name);
        if (seen.has(dest.toLowerCase())) continue;
        seen.add(dest.toLowerCase());
        let status = 'new';
        if (fs.existsSync(dest)) status = fs.statSync(dest).size === f.size ? 'same' : 'exists';
        items.push({ src: f.path, name: f.name, rule: rule.id, label: rule.label, emulator: emu.name, dest, status });
      }
    }
  }

  // Firmware (zip ou dossier de .nca)
  for (const src of firmwareSources(files)) {
    for (const rule of RULES.filter((r) => r.firmware)) {
      const prof = profileByName[rule.profile];
      const emus = emulators.filter((e) => e.exe && prof.exe.test(path.basename(e.exe)));
      const base = { src: src.path, name: src.name, rule: rule.id, label: rule.label, kind: src.kind };
      if (!emus.length) { items.push({ ...base, wanted: rule.profile, status: 'no-emulator' }); continue; }
      const seen = new Set();
      for (const emu of emus) {
        const dest = destOf(rule, emu, loc);
        if (seen.has(dest.toLowerCase())) continue;
        seen.add(dest.toLowerCase());
        const status = rule.manual ? 'manual' : listNca(dest).length >= NCA_MIN ? 'same' : 'new';
        items.push({ ...base, emulator: emu.name, dest, status, how: rule.how });
      }
    }
  }
  return items;
}

/** Copie les fichiers .nca d'un firmware (zip extrait d'abord) vers le dossier de l'émulateur. Renvoie le nombre copié. */
async function installFirmware(it) {
  let tmp = null;
  let from = it.src;
  if (it.kind === 'zip') {
    tmp = fs.mkdtempSync(path.join(os.tmpdir(), 'launcher-fw-'));
    await require('./installer').extract(it.src, tmp);
    from = tmp;
  }
  try {
    const ncas = listNca(from);
    if (!ncas.length) throw new Error('aucun fichier .nca dans ce firmware');
    fs.mkdirSync(it.dest, { recursive: true });
    let n = 0;
    for (const f of ncas) {
      const to = path.join(it.dest, path.basename(f));
      if (fs.existsSync(to)) continue;
      fs.copyFileSync(f, to, fs.constants.COPYFILE_EXCL);
      n++;
    }
    return n;
  } finally {
    if (tmp) fs.rmSync(tmp, { recursive: true, force: true });
  }
}

/** Copie les éléments « new » du plan. Renvoie { copied, failed: [{ name, error }] } */
async function applyExtras(plan) {
  const copied = [];
  const failed = [];
  for (const it of plan) {
    if (it.status !== 'new') continue;
    try {
      if (it.kind) {
        it.count = await installFirmware(it);
      } else {
        fs.mkdirSync(path.dirname(it.dest), { recursive: true });
        fs.copyFileSync(it.src, it.dest, fs.constants.COPYFILE_EXCL);
      }
      copied.push(it);
    } catch (err) {
      failed.push({ name: it.name, error: err.message });
    }
  }
  return { copied, failed };
}

/**
 * Fichiers requis qui manquent pour un émulateur : [{ label, why, dest }].
 * Vide si l'exécutable est introuvable (c'est déjà signalé ailleurs) ou si rien ne manque.
 */
function missingDependencies(emu, { locations: loc = locations } = {}) {
  if (!emu?.exe || !fs.existsSync(emu.exe)) return [];
  const out = [];
  for (const rule of RULES) {
    if (rule.noWarn || !profileByName[rule.profile].exe.test(path.basename(emu.exe))) continue;
    const dest = destOf(rule, emu, loc);
    if (rule.firmware) {
      if (!listNca(dest).length) out.push({ label: rule.label, why: rule.why, dest, how: rule.how });
      continue;
    }
    let names = [];
    try { names = fs.readdirSync(dest); } catch { /* dossier pas encore créé */ }
    const ok = names.some((n) => {
      let size = 0;
      try { size = fs.statSync(path.join(dest, n)).size; } catch { /* ignore */ }
      return (rule.required || rule.match)(n, size);
    });
    if (!ok) out.push({ label: rule.label, why: rule.why, dest });
  }
  return out;
}

module.exports = { planExtras, applyExtras, missingDependencies, RULES };

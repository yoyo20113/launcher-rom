// Fichiers complémentaires (BIOS, clés, firmware) : on donne un dossier, chaque fichier reconnu
// est copié au bon endroit de l'émulateur qui en a besoin.
// Ces fichiers viennent de TA console : ils ne sont pas fournis par le launcher.
const fs = require('fs');
const path = require('path');
const { PROFILES } = require('./profiles');

const MB = 1024 * 1024;
const MAX_DEPTH = 4;

// Chaque règle : quel fichier (match), pour quel émulateur (profile = nom d'un profil),
// et où le ranger par rapport au dossier de l'émulateur (dest).
// `dest(emuDir)` reçoit le dossier de l'exécutable et renvoie le dossier de destination.
const RULES = [
  { id: 'ps1-bios', label: 'BIOS PlayStation', profile: 'DuckStation',
    match: (n, size) => size === 512 * 1024 && /^(scph\d+|psx|ps-?\d|ps1|psone)/i.test(n) && /\.bin$/i.test(n),
    dest: (d) => path.join(d, 'bios'),
    why: 'obligatoire pour lancer les jeux PS1' },
  { id: 'ps2-bios', label: 'BIOS PlayStation 2', profile: 'PCSX2',
    match: (n, size) => (/^scph\d+.*\.bin$/i.test(n) && size >= 3.5 * MB) || /\.(rom1|rom2|erom|nvm|mec)$/i.test(n),
    dest: (d) => path.join(d, 'bios'),
    required: (n, size) => /^scph\d+.*\.bin$/i.test(n) && size >= 3.5 * MB,
    why: 'obligatoire pour lancer les jeux PS2' },
  { id: 'wiiu-keys', label: 'Clés Wii U', profile: 'Cemu',
    match: (n) => /^keys\.txt$/i.test(n),
    // Mode portable : Cemu lit ses fichiers dans <cemu>\portable
    dest: (d) => (fs.existsSync(path.join(d, 'portable')) ? path.join(d, 'portable') : d),
    where: (d) => [path.join(d, 'portable'), d],
    why: 'nécessaire pour les jeux Wii U chiffrés' },
  { id: '3ds-keys', label: 'Clés / fichiers système 3DS', profile: 'Azahar / Citra',
    match: (n) => /^(aes_keys\.txt|seeddb\.bin|boot9\.bin|sector0x58\.bin)$/i.test(n),
    dest: (d) => path.join(d, 'user', 'sysdata'),
    required: (n) => /^aes_keys\.txt$/i.test(n),
    why: 'nécessaire pour les jeux chiffrés et le déchiffreur' },
  { id: 'dc-bios', label: 'BIOS Dreamcast', profile: 'Flycast',
    match: (n) => /^dc_(boot|flash)\.bin$/i.test(n),
    dest: (d) => path.join(d, 'data'),
    required: (n) => /^dc_boot\.bin$/i.test(n),
    why: 'demandé par certains jeux' },
  { id: 'switch-keys-ryujinx', label: 'Clés Switch', profile: 'Ryujinx',
    match: (n) => /^(prod|title)\.keys$/i.test(n),
    dest: (d) => path.join(d, 'portable', 'system'),
    required: (n) => /^prod\.keys$/i.test(n),
    why: 'obligatoire pour lancer les jeux Switch' },
  { id: 'switch-keys-yuzu', label: 'Clés Switch', profile: 'Yuzu (fork)',
    match: (n) => /^(prod|title)\.keys$/i.test(n),
    dest: (d) => path.join(d, 'user', 'keys'),
    required: (n) => /^prod\.keys$/i.test(n),
    why: 'obligatoire pour lancer les jeux Switch' },
];

const profileByName = Object.fromEntries(PROFILES.map((p) => [p.name, p]));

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

/**
 * Analyse un dossier : pour chaque fichier reconnu, l'émulateur visé et la destination.
 * @param {string} folder
 * @param {Array<{id,name,exe}>} emulators  émulateurs de la config
 * @returns {Array<{ src, name, rule, label, emulator?, dest?, status }>}
 *   status : 'new' | 'same' (déjà là, identique) | 'exists' (déjà là, différent : jamais écrasé) | 'no-emulator'
 */
function planExtras(folder, emulators) {
  const items = [];
  for (const f of listFiles(folder)) {
    for (const rule of RULES) {
      if (!rule.match(f.name, f.size)) continue;
      const prof = profileByName[rule.profile];
      const emus = emulators.filter((e) => e.exe && prof.exe.test(path.basename(e.exe)));
      if (!emus.length) {
        items.push({ src: f.path, name: f.name, rule: rule.id, label: rule.label, wanted: rule.profile, status: 'no-emulator' });
        continue;
      }
      const seen = new Set();
      for (const emu of emus) {
        const dest = path.join(rule.dest(path.dirname(emu.exe)), f.name);
        if (seen.has(dest.toLowerCase())) continue;
        seen.add(dest.toLowerCase());
        let status = 'new';
        if (fs.existsSync(dest)) status = fs.statSync(dest).size === f.size ? 'same' : 'exists';
        items.push({ src: f.path, name: f.name, rule: rule.id, label: rule.label, emulator: emu.name, dest, status });
      }
    }
  }
  return items;
}

/** Copie les éléments « new » du plan. Renvoie { copied, failed: [{ name, error }] } */
function applyExtras(plan) {
  const copied = [];
  const failed = [];
  for (const it of plan) {
    if (it.status !== 'new') continue;
    try {
      fs.mkdirSync(path.dirname(it.dest), { recursive: true });
      fs.copyFileSync(it.src, it.dest, fs.constants.COPYFILE_EXCL);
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
function missingDependencies(emu) {
  if (!emu?.exe || !fs.existsSync(emu.exe)) return [];
  const dir = path.dirname(emu.exe);
  const out = [];
  for (const rule of RULES) {
    if (!profileByName[rule.profile].exe.test(path.basename(emu.exe))) continue;
    const ok = (rule.where ? rule.where(dir) : [rule.dest(dir)]).some((d) => {
      let names;
      try { names = fs.readdirSync(d); } catch { return false; }
      return names.some((n) => {
        let size = 0;
        try { size = fs.statSync(path.join(d, n)).size; } catch { /* ignore */ }
        return (rule.required || rule.match)(n, size);
      });
    });
    if (!ok) out.push({ label: rule.label, why: rule.why, dest: rule.dest(dir) });
  }
  return out;
}

module.exports = { planExtras, applyExtras, missingDependencies, RULES };

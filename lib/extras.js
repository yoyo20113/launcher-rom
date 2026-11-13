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
    dest: (d) => path.join(d, 'bios') },
  { id: 'ps2-bios', label: 'BIOS PlayStation 2', profile: 'PCSX2',
    match: (n, size) => (/^scph\d+.*\.bin$/i.test(n) && size >= 3.5 * MB) || /\.(rom1|rom2|erom|nvm|mec)$/i.test(n),
    dest: (d) => path.join(d, 'bios') },
  { id: 'wiiu-keys', label: 'Clés Wii U', profile: 'Cemu',
    match: (n) => /^keys\.txt$/i.test(n),
    // Mode portable : Cemu lit ses fichiers dans <cemu>\portable
    dest: (d) => (fs.existsSync(path.join(d, 'portable')) ? path.join(d, 'portable') : d) },
  { id: '3ds-keys', label: 'Clés / fichiers système 3DS', profile: 'Azahar / Citra',
    match: (n) => /^(aes_keys\.txt|seeddb\.bin|boot9\.bin|sector0x58\.bin)$/i.test(n),
    dest: (d) => path.join(d, 'user', 'sysdata') },
  { id: 'dc-bios', label: 'BIOS Dreamcast', profile: 'Flycast',
    match: (n) => /^dc_(boot|flash)\.bin$/i.test(n),
    dest: (d) => path.join(d, 'data') },
  { id: 'switch-keys-ryujinx', label: 'Clés Switch', profile: 'Ryujinx',
    match: (n) => /^(prod|title)\.keys$/i.test(n),
    dest: (d) => path.join(d, 'portable', 'system') },
  { id: 'switch-keys-yuzu', label: 'Clés Switch', profile: 'Yuzu (fork)',
    match: (n) => /^(prod|title)\.keys$/i.test(n),
    dest: (d) => path.join(d, 'user', 'keys') },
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

module.exports = { planExtras, applyExtras, RULES };

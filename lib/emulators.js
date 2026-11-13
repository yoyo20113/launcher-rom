// Profils d'émulateurs connus, détection automatique et lancement
const fs = require('fs');
const path = require('path');
const crypto = require('crypto');
const { spawn } = require('child_process');
const { PROFILES } = require('./profiles');

// Placeholders utilisables dans les arguments :
//   {rom}     chemin complet de la ROM
//   {romdir}  dossier de la ROM
//   {romname} nom du fichier sans extension (utile pour MAME)
//   {emudir}  dossier de l'émulateur
// Les profils (exécutable, consoles, arguments) sont dans ./profiles.
const PRESETS = PROFILES.filter((p) => !p.cores);
const RETROARCH = PROFILES.find((p) => p.cores);

const SKIP_DIRS = new Set(['windows', '$recycle.bin', 'node_modules', 'system volume information', 'cache', 'shaders', 'logs']);

function newId() {
  return crypto.randomUUID();
}

function findExes(root, maxDepth = 4) {
  const out = [];
  const walk = (dir, depth) => {
    let entries;
    try {
      entries = fs.readdirSync(dir, { withFileTypes: true });
    } catch {
      return;
    }
    for (const e of entries) {
      const full = path.join(dir, e.name);
      if (e.isFile() && e.name.toLowerCase().endsWith('.exe')) out.push(full);
      else if (e.isDirectory() && depth < maxDepth && !SKIP_DIRS.has(e.name.toLowerCase())) walk(full, depth + 1);
    }
  };
  walk(root, 0);
  return out;
}

function retroarchEntries(exePath) {
  const coresDir = path.join(path.dirname(exePath), 'cores');
  let available = new Set();
  try {
    available = new Set(
      fs.readdirSync(coresDir)
        .filter((f) => f.toLowerCase().endsWith('_libretro.dll'))
        .map((f) => f.slice(0, -'_libretro.dll'.length).toLowerCase())
    );
  } catch {
    /* pas de dossier cores */
  }
  // Regroupe les consoles par cœur choisi
  const byCore = new Map();
  for (const [system, cores] of Object.entries(RETROARCH.cores)) {
    const core = cores.find((c) => available.has(c));
    if (!core) continue;
    if (!byCore.has(core)) byCore.set(core, []);
    byCore.get(core).push(system);
  }
  return [...byCore.entries()].map(([core, systems]) => ({
    id: newId(),
    name: `RetroArch (${core})`,
    exe: exePath,
    args: `-L "{emudir}\\cores\\${core}_libretro.dll" -f "{rom}"`,
    systems,
  }));
}

/** Cherche les émulateurs connus dans un dossier (et ses sous-dossiers). */
function detectEmulators(root) {
  const found = [];
  for (const exe of findExes(root)) {
    const file = path.basename(exe);
    if (RETROARCH.exe.test(file)) {
      found.push(...retroarchEntries(exe));
      continue;
    }
    const preset = PRESETS.find((p) => p.exe.test(file));
    if (preset) {
      found.push({ id: newId(), name: preset.name, exe, args: preset.args, systems: [...preset.systems] });
    }
  }
  return found;
}

/** Découpe une ligne d'arguments en respectant les guillemets. */
function tokenize(template) {
  const tokens = [];
  const re = /"([^"]*)"|(\S+)/g;
  let m;
  while ((m = re.exec(template || ''))) tokens.push(m[1] !== undefined ? m[1] : m[2]);
  return tokens;
}

function buildCommand(emu, romPath) {
  const vars = {
    rom: romPath,
    romdir: path.dirname(romPath),
    romname: path.basename(romPath, path.extname(romPath)),
    emudir: path.dirname(emu.exe),
  };
  const args = tokenize(emu.args || '"{rom}"').map((t) => t.replace(/\{(rom|romdir|romname|emudir)\}/g, (_, k) => vars[k]));
  return { exe: emu.exe, args, cwd: vars.emudir };
}

/**
 * Lance le jeu. Rejette avec un message clair si quelque chose manque.
 * onExit(ms) : appelé quand l'émulateur se ferme, avec la durée de la session (temps de jeu).
 */
function launch(emu, romPath, onExit) {
  if (!fs.existsSync(romPath)) return Promise.reject(new Error(`ROM introuvable : ${romPath}`));
  if (!emu.exe || !fs.existsSync(emu.exe)) return Promise.reject(new Error(`Émulateur introuvable : ${emu.exe || '(chemin vide)'}`));
  const cmd = buildCommand(emu, romPath);
  return new Promise((resolve, reject) => {
    const child = spawn(cmd.exe, cmd.args, { cwd: cmd.cwd, detached: true, stdio: 'ignore', windowsHide: false });
    child.once('error', (err) => reject(new Error(`Impossible de lancer ${emu.name} : ${err.message}`)));
    child.once('spawn', () => {
      const start = Date.now();
      if (onExit) child.once('exit', () => onExit(Date.now() - start));
      child.unref();
      resolve(cmd);
    });
  });
}

module.exports = { PRESETS, detectEmulators, buildCommand, tokenize, launch, newId };

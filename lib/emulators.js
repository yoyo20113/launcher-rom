// Profils d'émulateurs connus, détection automatique et lancement
const fs = require('fs');
const path = require('path');
const crypto = require('crypto');
const { spawn } = require('child_process');

// Placeholders utilisables dans les arguments :
//   {rom}     chemin complet de la ROM
//   {romdir}  dossier de la ROM
//   {romname} nom du fichier sans extension (utile pour MAME)
//   {emudir}  dossier de l'émulateur
const PRESETS = [
  { name: 'Dolphin',      exe: /^dolphin\.exe$/i,                         systems: ['gamecube', 'wii'],  args: '-b -e "{rom}"' },
  { name: 'PCSX2',        exe: /^pcsx2(-qt)?(-[\w-]+)?\.exe$/i,           systems: ['ps2'],              args: '-batch -fullscreen "{rom}"' },
  { name: 'DuckStation',  exe: /^duckstation-qt[\w-]*\.exe$/i,            systems: ['ps1'],              args: '-batch -fullscreen "{rom}"' },
  { name: 'PPSSPP',       exe: /^ppssppwindows(64)?\.exe$/i,              systems: ['psp'],              args: '--fullscreen "{rom}"' },
  { name: 'Cemu',         exe: /^cemu\.exe$/i,                            systems: ['wiiu'],             args: '-f -g "{rom}"' },
  { name: 'Ryujinx',      exe: /^ryujinx\.exe$/i,                         systems: ['switch'],           args: '"{rom}"' },
  { name: 'Yuzu (fork)',  exe: /^(yuzu|suyu|sudachi|citron|eden)\.exe$/i, systems: ['switch'],           args: '-f -g "{rom}"' },
  { name: 'Azahar / Citra', exe: /^(azahar|citra-qt|lime3ds(-gui|-qt)?)\.exe$/i, systems: ['3ds'],      args: '"{rom}"' },
  { name: 'melonDS',      exe: /^melonds\.exe$/i,                         systems: ['nds'],              args: '"{rom}"' },
  { name: 'DeSmuME',      exe: /^desmume[\w-]*\.exe$/i,                   systems: ['nds'],              args: '"{rom}"' },
  { name: 'mGBA',         exe: /^mgba\.exe$/i,                            systems: ['gb', 'gbc', 'gba'], args: '-f "{rom}"' },
  { name: 'Snes9x',       exe: /^snes9x(-x64)?\.exe$/i,                   systems: ['snes'],             args: '"{rom}"' },
  { name: 'Project64',    exe: /^project64\.exe$/i,                       systems: ['n64'],              args: '"{rom}"' },
  { name: 'Mesen',        exe: /^mesen\.exe$/i,                           systems: ['nes', 'snes', 'gb', 'gbc', 'gba', 'mastersystem', 'gamegear'], args: '"{rom}"' },
  { name: 'FCEUX',        exe: /^fceux(64)?\.exe$/i,                      systems: ['nes'],              args: '"{rom}"' },
  { name: 'Kega Fusion',  exe: /^fusion\.exe$/i,                          systems: ['megadrive', 'mastersystem', 'gamegear'], args: '"{rom}"' },
  { name: 'Flycast',      exe: /^flycast\.exe$/i,                         systems: ['dreamcast'],        args: '"{rom}"' },
  { name: 'Redream',      exe: /^redream\.exe$/i,                         systems: ['dreamcast'],        args: '"{rom}"' },
  { name: 'MAME',         exe: /^mame(64)?\.exe$/i,                       systems: ['arcade'],           args: '-rompath "{romdir}" {romname}' },
];

// Cœurs RetroArch par console, par ordre de préférence
const RETROARCH_CORES = {
  nes: ['mesen', 'nestopia', 'fceumm'],
  snes: ['snes9x', 'bsnes', 'bsnes_hd_beta'],
  n64: ['mupen64plus_next', 'parallel_n64'],
  gb: ['gambatte', 'sameboy', 'mgba'],
  gbc: ['gambatte', 'sameboy', 'mgba'],
  gba: ['mgba', 'vba_next', 'gpsp'],
  nds: ['melonds', 'melondsds', 'desmume'],
  ps1: ['swanstation', 'pcsx_rearmed', 'mednafen_psx_hw', 'mednafen_psx'],
  psp: ['ppsspp'],
  megadrive: ['genesis_plus_gx', 'picodrive'],
  mastersystem: ['genesis_plus_gx', 'picodrive'],
  gamegear: ['genesis_plus_gx'],
  dreamcast: ['flycast'],
  arcade: ['fbneo', 'mame'],
  gamecube: ['dolphin'],
  wii: ['dolphin'],
};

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
  for (const [system, cores] of Object.entries(RETROARCH_CORES)) {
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
    if (/^retroarch\.exe$/i.test(file)) {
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

/** Lance le jeu. Rejette avec un message clair si quelque chose manque. */
function launch(emu, romPath) {
  if (!fs.existsSync(romPath)) return Promise.reject(new Error(`ROM introuvable : ${romPath}`));
  if (!emu.exe || !fs.existsSync(emu.exe)) return Promise.reject(new Error(`Émulateur introuvable : ${emu.exe || '(chemin vide)'}`));
  const cmd = buildCommand(emu, romPath);
  return new Promise((resolve, reject) => {
    const child = spawn(cmd.exe, cmd.args, { cwd: cmd.cwd, detached: true, stdio: 'ignore', windowsHide: false });
    child.once('error', (err) => reject(new Error(`Impossible de lancer ${emu.name} : ${err.message}`)));
    child.once('spawn', () => {
      child.unref();
      resolve(cmd);
    });
  });
}

module.exports = { PRESETS, detectEmulators, buildCommand, tokenize, launch, newId };

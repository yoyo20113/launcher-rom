// Profils d'émulateurs : une seule table pour la détection, le lancement ET l'installation.
// Ajouter un émulateur = ajouter un profil ici.
//   id       présent seulement si le launcher sait l'installer (avec `source`)
//   exe      regex du nom de l'exécutable (détection)
//   args     modèle d'arguments ({rom} {romdir} {romname} {emudir})
//   source   où télécharger : github | dolphin | retroarch (absent = détection seule)
//   portable fichiers/dossiers créés à côté de l'exécutable (mode portable)
//   cores    (RetroArch) cœurs préférés par console, par ordre ; installCores = ceux installés par le launcher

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
const RETROARCH_INSTALL_CORES = ['mesen', 'snes9x', 'mupen64plus_next', 'gambatte', 'mgba', 'genesis_plus_gx', 'fbneo'];

const PROFILES = [
  { name: 'RetroArch', id: 'retroarch', size: '~90 Mo', exe: /^retroarch\.exe$/i,
    cores: RETROARCH_CORES, installCores: RETROARCH_INSTALL_CORES,
    source: { type: 'retroarch' },
    note: 'Un seul programme pour toutes les consoles rétro. Installé avec les cœurs : ' + RETROARCH_INSTALL_CORES.join(', ') + '.' },
  { name: 'Dolphin', id: 'dolphin', size: '~25 Mo', exe: /^dolphin\.exe$/i, systems: ['gamecube', 'wii'], args: '-b -e "{rom}"',
    source: { type: 'dolphin' }, portable: { files: ['portable.txt'] } },
  { name: 'PCSX2', id: 'pcsx2', size: '~30 Mo', exe: /^pcsx2(-qt)?(-[\w-]+)?\.exe$/i, systems: ['ps2'], args: '-batch -fullscreen "{rom}"',
    source: { type: 'github', repo: 'PCSX2/pcsx2', asset: /^pcsx2-v[\d.]+-windows-x64-Qt\.7z$/ }, portable: { files: ['portable.ini'] },
    bios: 'BIOS PS2 requis, à copier dans le dossier « bios » de PCSX2.' },
  { name: 'DuckStation', id: 'duckstation', size: '~40 Mo', exe: /^duckstation-qt[\w-]*\.exe$/i, systems: ['ps1'], args: '-batch -fullscreen "{rom}"',
    source: { type: 'github', repo: 'stenzek/duckstation', asset: /^duckstation-windows-x64-release\.zip$/ }, portable: { files: ['portable.txt'] },
    bios: 'BIOS PS1 requis (ex : scph5502.bin), à copier dans le dossier « bios » de DuckStation.' },
  { name: 'PPSSPP', id: 'ppsspp', size: '~30 Mo', exe: /^ppssppwindows(64)?\.exe$/i, systems: ['psp'], args: '--fullscreen "{rom}"',
    source: { type: 'github', repo: 'hrydgard/ppsspp', asset: /^PPSSPP-v[\d.]+-Windows-x64\.zip$/ } },
  { name: 'Cemu', id: 'cemu', size: '~15 Mo', exe: /^cemu\.exe$/i, systems: ['wiiu'], args: '-f -g "{rom}"',
    source: { type: 'github', repo: 'cemu-project/Cemu', asset: /^cemu-[\d.]+-windows-x64\.zip$/ }, portable: { dirs: ['portable'] },
    bios: 'Les jeux chiffrés nécessitent les clés de ta console (keys.txt).' },
  { name: 'Ryujinx', exe: /^ryujinx\.exe$/i, systems: ['switch'], args: '"{rom}"' },
  { name: 'Yuzu (fork)', exe: /^(yuzu|suyu|sudachi|citron|eden)\.exe$/i, systems: ['switch'], args: '-f -g "{rom}"' },
  { name: 'Azahar / Citra', catalogName: 'Azahar', id: 'azahar', size: '~30 Mo', exe: /^(azahar|citra-qt|lime3ds(-gui|-qt)?)\.exe$/i, systems: ['3ds'], args: '"{rom}"',
    source: { type: 'github', repo: 'azahar-emu/azahar', asset: /^azahar-windows-msvc-[\d.]+\.zip$/ }, portable: { dirs: ['user'] },
    bios: 'Les jeux doivent être déchiffrés.' },
  { name: 'melonDS', id: 'melonds', size: '~15 Mo', exe: /^melonds\.exe$/i, systems: ['nds'], args: '"{rom}"',
    source: { type: 'github', repo: 'melonDS-emu/melonDS', asset: /^melonDS-[\d.]+-windows-x86_64\.zip$/ } },
  { name: 'DeSmuME', exe: /^desmume[\w-]*\.exe$/i, systems: ['nds'], args: '"{rom}"' },
  { name: 'mGBA', exe: /^mgba\.exe$/i, systems: ['gb', 'gbc', 'gba'], args: '-f "{rom}"' },
  { name: 'Snes9x', exe: /^snes9x(-x64)?\.exe$/i, systems: ['snes'], args: '"{rom}"' },
  { name: 'Project64', exe: /^project64\.exe$/i, systems: ['n64'], args: '"{rom}"' },
  { name: 'Mesen', exe: /^mesen\.exe$/i, systems: ['nes', 'snes', 'gb', 'gbc', 'gba', 'mastersystem', 'gamegear'], args: '"{rom}"' },
  { name: 'FCEUX', exe: /^fceux(64)?\.exe$/i, systems: ['nes'], args: '"{rom}"' },
  { name: 'Kega Fusion', exe: /^fusion\.exe$/i, systems: ['megadrive', 'mastersystem', 'gamegear'], args: '"{rom}"' },
  { name: 'Flycast', id: 'flycast', size: '~15 Mo', exe: /^flycast\.exe$/i, systems: ['dreamcast'], args: '"{rom}"',
    source: { type: 'github', repo: 'flyinghead/flycast', asset: /^flycast-win64-[\d.]+\.zip$/ },
    bios: 'Certains jeux demandent le BIOS Dreamcast (dc_boot.bin).' },
  { name: 'Redream', exe: /^redream\.exe$/i, systems: ['dreamcast'], args: '"{rom}"' },
  { name: 'MAME', exe: /^mame(64)?\.exe$/i, systems: ['arcade'], args: '-rompath "{romdir}" {romname}' },
];

/** Consoles d'un profil. RetroArch : celles qui ont au moins un cœur installé par le launcher. */
function systemsOf(p) {
  if (!p.cores) return p.systems;
  return Object.entries(p.cores).filter(([, list]) => list.some((c) => p.installCores.includes(c))).map(([s]) => s);
}

const path = require('path');
/** Profil d'après le nom de l'exécutable (undefined si inconnu). */
const profileForExe = (exe) => (exe ? PROFILES.find((p) => p.exe.test(path.basename(exe))) : undefined);

module.exports = { PROFILES, systemsOf, profileForExe };

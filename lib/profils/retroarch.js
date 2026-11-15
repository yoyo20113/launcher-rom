// RetroArch : un seul programme pour toutes les consoles rétro, avec un cœur par console.
const path = require('path');

// Cœurs par console, par ordre de préférence
const CORES = {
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
// Cœurs installés par le launcher
const INSTALL_CORES = ['mesen', 'snes9x', 'mupen64plus_next', 'gambatte', 'mgba', 'genesis_plus_gx', 'fbneo'];

module.exports = {
  name: 'RetroArch', id: 'retroarch', size: '~90 Mo', exe: /^retroarch\.exe$/i,
  cores: CORES, installCores: INSTALL_CORES,
  source: { type: 'retroarch' },
  note: 'Un seul programme pour toutes les consoles rétro. Installé avec les cœurs : ' + INSTALL_CORES.join(', ') + '.',
  // retroarch.cfg à côté de l'exécutable (version zip comme installée), sinon %APPDATA%\RetroArch
  data: {
    portable: { marker: 'retroarch.cfg', dir: '' },
    standard: (sys) => [path.join(sys.appdata, 'RetroArch')],
    create: 'exe',
  },
};

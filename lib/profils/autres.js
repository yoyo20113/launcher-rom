// Émulateurs reconnus seulement pour la détection et le lancement : rien n'est lu ni écrit dans leurs données.
module.exports = [
  { name: 'DeSmuME', id: 'desmume', exe: /^desmume[\w-]*\.exe$/i, systems: ['nds'], args: '"{rom}"' },
  { name: 'mGBA', id: 'mgba', exe: /^mgba\.exe$/i, systems: ['gb', 'gbc', 'gba'], args: '-f "{rom}"' },
  { name: 'Snes9x', id: 'snes9x', exe: /^snes9x(-x64)?\.exe$/i, systems: ['snes'], args: '"{rom}"' },
  { name: 'Project64', id: 'project64', exe: /^project64\.exe$/i, systems: ['n64'], args: '"{rom}"' },
  { name: 'Mesen', id: 'mesen', exe: /^mesen\.exe$/i, systems: ['nes', 'snes', 'gb', 'gbc', 'gba', 'mastersystem', 'gamegear'], args: '"{rom}"' },
  { name: 'FCEUX', id: 'fceux', exe: /^fceux(64)?\.exe$/i, systems: ['nes'], args: '"{rom}"' },
  { name: 'Kega Fusion', id: 'fusion', exe: /^fusion\.exe$/i, systems: ['megadrive', 'mastersystem', 'gamegear'], args: '"{rom}"' },
  { name: 'Redream', id: 'redream', exe: /^redream\.exe$/i, systems: ['dreamcast'], args: '"{rom}"' },
  { name: 'MAME', id: 'mame', exe: /^mame(64)?\.exe$/i, systems: ['arcade'], args: '-rompath "{romdir}" {romname}' },
];

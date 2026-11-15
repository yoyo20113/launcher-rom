const path = require('path');

module.exports = {
  name: 'Azahar / Citra', catalogName: 'Azahar', id: 'azahar', size: '~30 Mo', exe: /^(azahar|citra-qt|lime3ds(-gui|-qt)?)\.exe$/i, systems: ['3ds'], args: '"{rom}"',
  source: { type: 'github', repo: 'azahar-emu/azahar', asset: /^azahar-windows-msvc-[\d.]+\.zip$/ }, portable: { dirs: ['user'] },
  bios: 'Les jeux doivent être déchiffrés.',
  data: {
    portable: { marker: 'user', dir: 'user' },
    standard: (sys) => ['Azahar', 'Citra', 'Lime3DS'].map((n) => path.join(sys.appdata, n)),
  },
};

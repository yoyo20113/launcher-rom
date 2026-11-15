const path = require('path');

module.exports = {
  name: 'Flycast', id: 'flycast', size: '~15 Mo', exe: /^flycast\.exe$/i, systems: ['dreamcast'], args: '"{rom}"',
  source: { type: 'github', repo: 'flyinghead/flycast', asset: /^flycast-win64-[\d.]+\.zip$/ },
  bios: 'Certains jeux demandent le BIOS Dreamcast (dc_boot.bin).',
  // Sous Windows, Flycast crée emu.cfg et data\ à côté de son exécutable
  data: {
    portable: { marker: 'emu.cfg', dir: '' },
    standard: (sys) => [path.join(sys.appdata, 'flycast')],
    create: 'exe',
  },
};

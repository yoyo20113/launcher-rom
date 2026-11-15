const path = require('path');

module.exports = {
  name: 'Cemu', id: 'cemu', size: '~15 Mo', exe: /^cemu\.exe$/i, systems: ['wiiu'], args: '-f -g "{rom}"',
  source: { type: 'github', repo: 'cemu-project/Cemu', asset: /^cemu-[\d.]+-windows-x64\.zip$/ }, portable: { dirs: ['portable'] },
  bios: 'Les jeux chiffrés nécessitent les clés de ta console (keys.txt).',
  // Cemu 2 : dossier « portable » ; Cemu 1 : tout à côté de l'exécutable
  data: {
    portable: [{ marker: 'portable', dir: 'portable' }, { marker: 'settings.xml', dir: '' }],
    standard: (sys) => [path.join(sys.appdata, 'Cemu')],
  },
};

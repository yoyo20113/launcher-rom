const path = require('path');

module.exports = {
  name: 'DuckStation', id: 'duckstation', size: '~40 Mo', exe: /^duckstation-qt[\w-]*\.exe$/i, systems: ['ps1'], args: '-batch -fullscreen "{rom}"',
  source: { type: 'github', repo: 'stenzek/duckstation', asset: /^duckstation-windows-x64-release\.zip$/ }, portable: { files: ['portable.txt'] },
  bios: 'BIOS PS1 requis (ex : scph5502.bin), à copier dans le dossier « bios » de DuckStation.',
  // Les anciennes versions rangent tout dans Documents, les récentes dans LocalAppData
  data: {
    portable: { marker: ['portable.txt', 'settings.ini'], dir: '' },
    standard: (sys) => [path.join(sys.documents, 'DuckStation'), path.join(sys.localappdata, 'DuckStation')],
  },
};

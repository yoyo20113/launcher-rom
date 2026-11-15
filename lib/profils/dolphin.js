const path = require('path');

module.exports = {
  name: 'Dolphin', id: 'dolphin', size: '~25 Mo', exe: /^dolphin\.exe$/i, systems: ['gamecube', 'wii'], args: '-b -e "{rom}"',
  source: { type: 'dolphin' }, portable: { files: ['portable.txt'] },
  data: {
    portable: { marker: 'portable.txt', dir: 'User' },
    standard: (sys) => [path.join(sys.appdata, 'Dolphin Emulator'), path.join(sys.documents, 'Dolphin Emulator')],
  },
};

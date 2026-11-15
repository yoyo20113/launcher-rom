const path = require('path');

module.exports = {
  name: 'melonDS', id: 'melonds', size: '~15 Mo', exe: /^melonds\.exe$/i, systems: ['nds'], args: '"{rom}"',
  source: { type: 'github', repo: 'melonDS-emu/melonDS', asset: /^melonDS-[\d.]+-windows-x86_64\.zip$/ },
  // melonDS lit d'abord les réglages posés à côté de son exécutable : c'est là qu'ils vont s'il n'a jamais été lancé
  data: {
    portable: { marker: ['melonDS.toml', 'melonDS.ini'], dir: '' },
    standard: (sys) => [path.join(sys.appdata, 'melonDS'), path.join(sys.localappdata, 'melonDS')],
    create: 'exe',
  },
};

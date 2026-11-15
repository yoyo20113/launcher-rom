const path = require('path');

module.exports = {
  name: 'PCSX2', id: 'pcsx2', size: '~30 Mo', exe: /^pcsx2(-qt)?(-[\w-]+)?\.exe$/i, systems: ['ps2'], args: '-batch -fullscreen "{rom}"',
  source: { type: 'github', repo: 'PCSX2/pcsx2', asset: /^pcsx2-v[\d.]+-windows-x64-Qt\.7z$/ }, portable: { files: ['portable.ini'] },
  bios: 'BIOS PS2 requis, à copier dans le dossier « bios » de PCSX2.',
  data: {
    portable: { marker: ['portable.ini', 'portable.txt'], dir: '' },
    standard: (sys) => [path.join(sys.documents, 'PCSX2')],
  },
};

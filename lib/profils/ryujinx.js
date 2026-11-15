const path = require('path');

module.exports = {
  name: 'Ryujinx', id: 'ryujinx', exe: /^ryujinx\.exe$/i, systems: ['switch'], args: '"{rom}"',
  data: {
    portable: { marker: 'portable', dir: 'portable' },
    standard: (sys) => [path.join(sys.appdata, 'Ryujinx')],
  },
};

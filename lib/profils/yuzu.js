const path = require('path');

module.exports = {
  name: 'Yuzu (fork)', id: 'yuzu', exe: /^(yuzu|suyu|sudachi|citron|eden)\.exe$/i, systems: ['switch'], args: '-f -g "{rom}"',
  // Chaque fork range ses données sous son propre nom (%APPDATA%\eden, %APPDATA%\citron…)
  data: {
    portable: { marker: 'user', dir: 'user' },
    standard: (sys, exe) => [path.join(sys.appdata, path.basename(exe, path.extname(exe)))],
  },
};

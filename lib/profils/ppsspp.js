const path = require('path');

module.exports = {
  name: 'PPSSPP', id: 'ppsspp', size: '~30 Mo', exe: /^ppssppwindows(64)?\.exe$/i, systems: ['psp'], args: '--fullscreen "{rom}"',
  source: { type: 'github', repo: 'hrydgard/ppsspp', asset: /^PPSSPP-v[\d.]+-Windows-x64\.zip$/ },
  // Portable par défaut (memstick à côté de l'exécutable), sauf la version installée, qui pose installed.txt
  data: {
    portable: { unless: 'installed.txt', dir: 'memstick' },
    standard: (sys) => [path.join(sys.documents, 'PPSSPP')],
  },
};

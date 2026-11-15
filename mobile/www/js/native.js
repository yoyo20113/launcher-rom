// Accès à Android (plugin Java LauncherPlugin) et au bouton Retour.
// Dans un navigateur d'ordinateur (npm run preview), un mode démo le remplace : faux dossier de ROMs,
// lancement simulé. Ça sert à travailler l'interface sans téléphone.
(function (root) {
  const cap = root.capacitorExports;
  const isNative = !!(cap && cap.Capacitor && cap.Capacitor.isNativePlatform());

  const DEMO_FILES = [
    ['SNES', 'Super Mario World (USA).sfc'],
    ['SNES', 'Legend of Zelda, The - A Link to the Past (USA).sfc'],
    ['SNES', 'Super Metroid (Japan, USA) (En,Ja).sfc'],
    ['SNES', 'Donkey Kong Country (USA) (Rev 2).sfc'],
    ['SNES', 'Chrono Trigger (USA).sfc'],
    ['SNES', 'Super Mario Kart (USA).sfc'],
    ['SNES', 'Super Mario World.png'],
    ['NES', 'Super Mario Bros. 3 (USA) (Rev 1).nes'],
    ['NES', 'Metroid (USA).nes'],
    ['GBA', 'Pokemon - Emerald Version (USA, Europe).gba'],
    ['GBA', 'Metroid Fusion (USA).gba'],
    ['GBA', 'Mario Kart - Super Circuit (USA).gba'],
    ['GB', 'Tetris (World) (Rev 1).gb'],
    ['GBC', 'Pokemon - Crystal Version (USA, Europe) (Rev 1).gbc'],
    ['N64', 'Super Mario 64 (USA).z64'],
    ['N64', 'Legend of Zelda, The - Ocarina of Time (USA).z64'],
    ['N64', 'Mario Kart 64 (USA).z64'],
    ['NDS', 'New Super Mario Bros. (USA).nds'],
    ['NDS', 'Mario Kart DS (USA, Australia) (En,Fr,De,Es,It).nds'],
    ['PS1', 'Crash Bandicoot (USA).chd'],
    ['PS1', 'Final Fantasy VII (USA) (Disc 1).chd'],
    ['PSP', 'God of War - Chains of Olympus (USA).iso'],
    ['PS2', 'Shadow of the Colossus (USA).iso'],
    ['GameCube', 'Super Smash Bros. Melee (USA) (En,Ja) (Rev 2).rvz'],
    ['Wii', 'Mario Kart Wii (USA).wbfs'],
    ['Mega Drive', 'Sonic The Hedgehog 2 (World) (Rev A).md'],
    ['Dreamcast', 'Sonic Adventure (USA).gdi'],
    ['Switch', 'The Legend of Zelda Breath of the Wild [01007EF00011E000][v0].nsp'],
    ['3DS', 'Pokemon Y (Europe).3ds'],
    ['Divers', 'readme.txt'],
  ];

  const demo = {
    folders: [{ uri: 'demo://ROMs', name: 'ROMs (démo)', write: true }],
    async pickFolder() { return { uri: 'demo://ROMs', name: 'ROMs (démo)' }; },
    async folders() { return { folders: this.folders }; },
    async releaseFolder() { return {}; },
    async scan({ uri }) {
      await new Promise((r) => setTimeout(r, 300));
      return {
        files: DEMO_FILES.map(([dir, name], i) => ({
          uri: `${uri}/${dir}/${encodeURIComponent(name)}`,
          id: `primary:ROMs/${dir}/${name}`,
          name, size: 1048576 * (4 + (i % 9) * 37), modified: Date.now() - i * 864e5,
          dirs: ['ROMs', dir],
        })),
        truncated: false,
      };
    },
    async thumbnail() { throw new Error('pas de miniature en démo'); },
    async installed({ packages }) {
      const have = new Set(['com.retroarch.aarch64', 'org.ppsspp.ppsspp', 'org.dolphinemu.dolphinemu', 'me.magnum.melonds']);
      return { installed: packages.filter((p) => have.has(p)) };
    },
    async launch(intent) {
      console.log('[démo] Intent', intent);
      return {};
    },
    async openApp() { return {}; },
    async openUrl({ url }) { root.open(url, '_blank', 'noopener'); return {}; },
  };

  const Launcher = isNative ? cap.registerPlugin('Launcher') : demo;
  const App = isNative ? cap.registerPlugin('App') : null;

  root.LR = root.LR || {};
  root.LR.native = {
    isNative,
    Launcher,
    /** Bouton Retour d'Android ; handler() renvoie true s'il a fermé quelque chose. */
    onBack(handler) {
      if (App) App.addListener('backButton', () => { if (!handler()) App.minimizeApp(); });
      root.addEventListener('keydown', (e) => {
        if (e.key === 'Escape' || e.key === 'GoBack' || e.key === 'BrowserBack') { if (handler()) e.preventDefault(); }
      });
    },
    /** Retour au premier plan (après une partie) : rafraîchir les émulateurs installés. */
    onResume(handler) {
      if (App) App.addListener('resume', handler);
      else root.addEventListener('focus', handler);
    },
  };
})(window);

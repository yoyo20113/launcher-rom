// Émulateurs Android connus et façon de leur passer un jeu (Intent).
//
// Dans un profil, launch décrit l'Intent ; on y remplace :
//   {uri}  l'URI content:// de la ROM (l'émulateur reçoit le droit de la lire)
//   {path} son chemin de fichier (/storage/emulated/0/…), pour les émulateurs qui n'acceptent que ça
//   {pkg}  le paquet de l'émulateur trouvé sur le téléphone
//   {core} (RetroArch) le cœur choisi pour la console
//
// Les noms d'activités viennent de la documentation des émulateurs et des frontends Android
// (ES-DE, Daijishō). Un émulateur qui change d'activité : « Ouvrir avec… » prend le relais.
(function (root, factory) {
  if (typeof module === 'object' && module.exports) module.exports = factory();
  else (root.LR = root.LR || {}).emulators = factory();
})(typeof window !== 'undefined' ? window : globalThis, function () {
  const play = (id) => `https://play.google.com/store/apps/details?id=${id}`;

  // Cœurs RetroArch par console (noms des cœurs Android), du préféré au suivant
  const RETROARCH_CORES = {
    nes: ['mesen', 'nestopia', 'fceumm'],
    snes: ['snes9x', 'bsnes'],
    n64: ['mupen64plus_next_gles3', 'parallel_n64'],
    gb: ['gambatte', 'sameboy', 'mgba'],
    gbc: ['gambatte', 'sameboy', 'mgba'],
    gba: ['mgba', 'vba_next', 'gpsp'],
    nds: ['melonds', 'desmume'],
    ps1: ['swanstation', 'pcsx_rearmed'],
    psp: ['ppsspp'],
    megadrive: ['genesis_plus_gx', 'picodrive'],
    mastersystem: ['genesis_plus_gx', 'picodrive'],
    gamegear: ['genesis_plus_gx'],
    dreamcast: ['flycast'],
    arcade: ['fbneo', 'mame2003_plus'],
  };

  const PROFILES = [
    {
      id: 'retroarch', name: 'RetroArch', packages: ['com.retroarch.aarch64', 'com.retroarch', 'com.retroarch.ra32'],
      systems: Object.keys(RETROARCH_CORES), store: play('com.retroarch.aarch64'), needsPath: true,
      note: 'Toutes les consoles rétro. Installe les cœurs dans RetroArch (Menu principal → Charger un cœur → Télécharger) et donne-lui l\'accès à tous les fichiers.',
      launch: {
        component: '{pkg}/com.retroarch.browser.retroactivity.RetroActivityFuture',
        action: 'android.intent.action.MAIN',
        extras: {
          ROM: '{path}',
          LIBRETRO: '/data/data/{pkg}/cores/{core}_libretro_android.so',
          CONFIGFILE: '/storage/emulated/0/Android/data/{pkg}/files/retroarch.cfg',
          IME: 'com.android.inputmethod.latin/.LatinIME',
          DATADIR: '/data/data/{pkg}',
          SDCARD: '/storage/emulated/0',
          EXTERNAL: '/storage/emulated/0/Android/data/{pkg}/files',
        },
        clearTask: true,
      },
    },
    {
      id: 'duckstation', name: 'DuckStation', packages: ['com.github.stenzek.duckstation'], systems: ['ps1'],
      store: 'https://www.duckstation.org/', note: 'BIOS PS1 requis (à choisir dans les réglages de DuckStation).',
      launch: { component: '{pkg}/.EmulationActivity', action: 'android.intent.action.MAIN', extras: { bootPath: '{uri}' }, clearTask: true },
    },
    {
      id: 'nethersx2', name: 'NetherSX2 / AetherSX2', packages: ['xyz.aethersx2.android'], systems: ['ps2'],
      store: null, note: 'BIOS PS2 requis. Pas sur le Play Store : à installer toi-même.',
      launch: { component: '{pkg}/.EmulationActivity', action: 'android.intent.action.MAIN', extras: { bootPath: '{uri}' }, clearTask: true },
    },
    {
      id: 'ppsspp', name: 'PPSSPP', packages: ['org.ppsspp.ppsspp', 'org.ppsspp.ppssppgold'], systems: ['psp'],
      store: play('org.ppsspp.ppsspp'),
      launch: { component: '{pkg}/org.ppsspp.ppsspp.PpssppActivity', action: 'android.intent.action.VIEW', data: '{uri}', extras: { 'org.ppsspp.ppsspp.Shortcuts': '{uri}' }, clearTask: true },
    },
    {
      id: 'dolphin', name: 'Dolphin', packages: ['org.dolphinemu.dolphinemu'], systems: ['gamecube', 'wii'],
      store: play('org.dolphinemu.dolphinemu'),
      launch: { component: '{pkg}/.ui.main.MainActivity', action: 'android.intent.action.VIEW', extras: { AutoStartFile: '{uri}' }, clearTask: true },
    },
    {
      id: 'melonds', name: 'melonDS', packages: ['me.magnum.melonds'], systems: ['nds'], store: play('me.magnum.melonds'),
      launch: { component: '{pkg}/.ui.emulator.EmulatorActivity', action: 'android.intent.action.MAIN', extras: { uri: '{uri}' }, clearTask: true },
    },
    {
      id: 'drastic', name: 'DraStic', packages: ['com.dsemu.drastic'], systems: ['nds'], store: play('com.dsemu.drastic'), needsPath: true,
      launch: { component: '{pkg}/.DraSticActivity', action: 'android.intent.action.VIEW', extras: { GAMEPATH: '{path}' }, clearTask: true },
    },
    {
      id: 'azahar', name: 'Azahar', packages: ['org.azahar_emu.azahar', 'io.github.lime3ds.android'], systems: ['3ds'],
      store: 'https://github.com/azahar-emu/azahar/releases', note: 'Jeux 3DS déchiffrés seulement (le déchiffreur est dans la version PC).',
      launch: { action: 'android.intent.action.VIEW', data: '{uri}', clearTask: true },
    },
    {
      id: 'eden', name: 'Eden', packages: ['dev.eden.eden_emulator'], systems: ['switch'],
      store: null, note: 'Clés (prod.keys) et firmware de ta console requis, à installer dans Eden.',
      launch: { component: '{pkg}/org.yuzu.yuzu_emu.activities.EmulationActivity', action: 'android.intent.action.VIEW', data: '{uri}', clearTask: true },
    },
    {
      id: 'flycast', name: 'Flycast', packages: ['com.flycast.emulator'], systems: ['dreamcast', 'arcade'], store: play('com.flycast.emulator'),
      launch: { component: '{pkg}/.MainActivity', action: 'android.intent.action.VIEW', data: '{uri}', clearTask: true },
    },
    {
      id: 'mupen64plusfz', name: 'Mupen64Plus FZ', packages: ['org.mupen64plusae.v3.fzurita'], systems: ['n64'],
      store: play('org.mupen64plusae.v3.fzurita'),
      launch: { component: '{pkg}/paulscode.android.mupen64plusae.SplashActivity', action: 'android.intent.action.VIEW', data: '{uri}', clearTask: true },
    },
  ];

  // « Ouvrir avec… » : Android propose les apps qui savent ouvrir le fichier
  const GENERIC = {
    id: 'generic', name: 'Ouvrir avec… (choisir l\'app)', packages: [], systems: [], generic: true,
    launch: { action: 'android.intent.action.VIEW', data: '{uri}', chooser: true },
  };

  // Émulateur préféré par console quand plusieurs sont installés
  const PREFERRED = {
    nes: ['retroarch'], snes: ['retroarch'], n64: ['mupen64plusfz', 'retroarch'],
    gb: ['retroarch'], gbc: ['retroarch'], gba: ['retroarch'],
    nds: ['melonds', 'drastic', 'retroarch'], '3ds': ['azahar'],
    gamecube: ['dolphin'], wii: ['dolphin'], wiiu: [], switch: ['eden'],
    ps1: ['duckstation', 'retroarch'], ps2: ['nethersx2'], psp: ['ppsspp', 'retroarch'],
    megadrive: ['retroarch'], mastersystem: ['retroarch'], gamegear: ['retroarch'],
    dreamcast: ['flycast', 'retroarch'], arcade: ['retroarch', 'flycast'],
  };

  const byId = Object.fromEntries([...PROFILES, GENERIC].map((p) => [p.id, p]));
  const allPackages = () => [...new Set(PROFILES.flatMap((p) => p.packages))];

  /**
   * Chemin de fichier d'une ROM d'après son document id SAF, ou null.
   *   « primary:ROMs/SNES/jeu.sfc » -> /storage/emulated/0/ROMs/SNES/jeu.sfc
   *   « 1A2B-3C4D:ROMs/jeu.iso »    -> /storage/1A2B-3C4D/ROMs/jeu.iso (carte SD)
   *   « raw:/storage/… »            -> /storage/…
   */
  function docPath(docId) {
    const m = /^([^:]+):(.*)$/s.exec(docId || '');
    if (!m) return null;
    const [, vol, rel] = m;
    if (vol === 'primary') return `/storage/emulated/0/${rel}`;
    if (vol === 'raw') return rel.startsWith('/') ? rel : null;
    if (/^[0-9A-F]{4}-[0-9A-F]{4}$/i.test(vol)) return `/storage/${vol}/${rel}`;
    return null;
  }

  /** Paquet installé d'un profil (le premier de la liste), ou null. */
  function installedPackage(profile, installed) {
    return (profile.packages || []).find((p) => installed.has(p)) || null;
  }

  /** Profils capables de lancer une console, installés d'abord. */
  function profilesFor(system, installed, custom = []) {
    const list = [...PROFILES.filter((p) => p.systems.includes(system)), ...custom.filter((c) => !c.systems?.length || c.systems.includes(system))];
    return list.sort((a, b) => Number(!!installedPackage(b, installed)) - Number(!!installedPackage(a, installed)));
  }

  /** Profil à utiliser : choix du jeu, sinon de la console, sinon le préféré installé, sinon « Ouvrir avec… ». */
  function resolveProfile({ system, gameId }, settings, installed) {
    const custom = settings.customEmus || [];
    const find = (id) => byId[id] || custom.find((c) => c.id === id) || null;
    const chosen = find(settings.gameEmu?.[gameId]) || find(settings.systemEmu?.[system]);
    if (chosen) return chosen;
    for (const id of PREFERRED[system] || []) {
      if (installedPackage(byId[id], installed)) return byId[id];
    }
    for (const p of profilesFor(system, installed, custom)) if (installedPackage(p, installed)) return p;
    return GENERIC;
  }

  /** Cœur RetroArch d'une console (réglage, sinon le premier conseillé). */
  function coreFor(system, settings) {
    return settings.cores?.[system] || (RETROARCH_CORES[system] || [])[0] || '';
  }

  /**
   * Intent à envoyer au plugin natif pour lancer un jeu avec un profil.
   * Lève une erreur claire si l'émulateur a besoin d'un chemin de fichier introuvable.
   */
  function buildIntent(profile, game, { installed, settings }) {
    const pkg = installedPackage(profile, installed) || profile.packages?.[0] || '';
    const path = docPath(game.docId);
    const needsPath = JSON.stringify(profile.launch).includes('{path}');
    if (needsPath && !path) {
      throw new Error(`${profile.name} a besoin du chemin du fichier, introuvable pour ce dossier. Choisis un dossier de la mémoire interne ou de la carte SD (pas « Téléchargements » ni un dossier cloud).`);
    }
    const vars = { uri: game.uri, path: path || '', pkg, core: coreFor(game.system, settings) };
    const fill = (s) => String(s).replace(/\{(uri|path|pkg|core)\}/g, (_, k) => vars[k]);
    const l = profile.launch;
    const intent = { action: l.action || 'android.intent.action.VIEW' };
    if (l.component) intent.component = fill(l.component);
    else if (pkg) intent.package = pkg;
    if (l.data) intent.data = fill(l.data);
    if (l.mime) intent.mime = l.mime;
    if (l.extras) intent.extras = Object.fromEntries(Object.entries(l.extras).map(([k, v]) => [k, fill(v)]));
    if (l.clearTask) intent.clearTask = true;
    if (l.chooser) { intent.chooser = true; intent.title = `Ouvrir ${game.name} avec…`; }
    return intent;
  }

  /** Profil personnalisé (réglages) -> profil utilisable. mode : 'data' (Intent VIEW) ou 'extra' (clé donnée). */
  function customProfile({ id, name, pkg, activity, action, mode, extraKey, value, systems }) {
    const v = value === 'path' ? '{path}' : '{uri}';
    const launch = { action: action || 'android.intent.action.VIEW', clearTask: true };
    if (activity) launch.component = `{pkg}/${activity}`;
    if (mode === 'extra' && extraKey) launch.extras = { [extraKey]: v };
    else launch.data = v;
    return { id, name: name || pkg, packages: [pkg], systems: systems || [], custom: true, launch, needsPath: value === 'path' };
  }

  return { PROFILES, GENERIC, PREFERRED, RETROARCH_CORES, byId, allPackages, docPath, installedPackage, profilesFor, resolveProfile, coreFor, buildIntent, customProfile };
});

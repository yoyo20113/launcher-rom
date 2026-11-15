// Jaquettes. Sur Android, pas de base de 1,7 Go comme sur PC : elles viennent en ligne au besoin.
//   1. image du même nom que la ROM dans le dossier (à côté, covers/, covers/<console>/) ;
//   2. sinon libretro-thumbnails : la liste des jaquettes de la console est téléchargée une fois
//      (gardée 14 jours), le titre le plus proche est trouvé avec les règles de la version PC
//      (lib/titlematch.js), puis l'image vient de thumbnails.libretro.com et reste en cache.
(function (root) {
  const { titleKey, createTitleIndex } = root.LRShared.titlematch;
  const { store, native } = root.LR;

  const LIBRETRO = {
    nes: 'Nintendo - Nintendo Entertainment System',
    snes: 'Nintendo - Super Nintendo Entertainment System',
    n64: 'Nintendo - Nintendo 64',
    gb: 'Nintendo - Game Boy',
    gbc: 'Nintendo - Game Boy Color',
    gba: 'Nintendo - Game Boy Advance',
    nds: 'Nintendo - Nintendo DS',
    '3ds': 'Nintendo - Nintendo 3DS',
    gamecube: 'Nintendo - GameCube',
    wii: 'Nintendo - Wii',
    wiiu: 'Nintendo - Wii U',
    ps1: 'Sony - PlayStation',
    ps2: 'Sony - PlayStation 2',
    psp: 'Sony - PlayStation Portable',
    megadrive: 'Sega - Mega Drive - Genesis',
    mastersystem: 'Sega - Master System - Mark III',
    gamegear: 'Sega - Game Gear',
    dreamcast: 'Sega - Dreamcast',
    arcade: 'FBNeo - Arcade Games',
  };
  const MAX_AGE = 14 * 864e5;
  // Région la plus proche d'abord (comme la base PC) : France > Europe > Monde > USA…
  const REGIONS = ['France', 'Europe', 'World', 'USA', 'Canada', 'UK', 'Australia', 'Germany', 'Spain', 'Italy', 'Japan'];
  const regionRank = (name) => {
    const tags = (name.match(/\(([^)]*)\)/g) || []).join(',');
    const i = REGIONS.findIndex((r) => tags.includes(r));
    return i < 0 ? REGIONS.length : i;
  };

  const indexes = new Map(); // console -> Promise<index|null>
  const failedAt = new Map(); // console -> date du dernier échec (pas de nouvel essai pendant 10 min)
  let lastError = null;

  async function github(url) {
    const res = await fetch(url, { headers: { Accept: 'application/vnd.github+json' } });
    if (res.status === 403 || res.status === 429) throw new Error('GitHub limite les téléchargements de listes de jaquettes (60 par heure) : réessaie plus tard.');
    if (!res.ok) throw new Error(`Liste des jaquettes indisponible (HTTP ${res.status})`);
    return res.json();
  }

  // Deux petites requêtes plutôt que l'arbre complet du dépôt (jusqu'à 20 Mo, refusé pour les plus gros) :
  // la racine, puis seulement le dossier Named_Boxarts
  async function fetchNames(system) {
    const api = `https://api.github.com/repos/libretro-thumbnails/${LIBRETRO[system].replace(/ /g, '_')}/git/trees`;
    const rootTree = await github(`${api}/HEAD`);
    const dir = rootTree.tree.find((x) => x.path === 'Named_Boxarts' && x.type === 'tree');
    if (!dir) return [];
    const tree = await github(`${api}/${dir.sha}`);
    return tree.tree
      .filter((x) => x.type === 'blob' && x.path.endsWith('.png'))
      .map((x) => ({ name: x.path.slice(0, -4), link: x.mode === '120000' }))
      // Vraie image avant lien, région proche, nom court : à clé égale, la première gagne
      .sort((a, b) => (a.link - b.link) || (regionRank(a.name) - regionRank(b.name)) || (a.name.length - b.name.length))
      .map((x) => x.name);
  }

  function loadIndex(system) {
    if (!LIBRETRO[system]) return Promise.resolve(null);
    if (!indexes.has(system) && Date.now() - (failedAt.get(system) || 0) < 10 * 60e3) return Promise.resolve(null);
    if (!indexes.has(system)) {
      indexes.set(system, (async () => {
        let cached = await store.big.get(`covers:${system}`);
        if (!cached || Date.now() - cached.at > MAX_AGE) {
          try {
            cached = { at: Date.now(), names: await fetchNames(system) };
            await store.big.set(`covers:${system}`, cached);
          } catch (e) {
            lastError = e.message;
            if (!cached) { indexes.delete(system); failedAt.set(system, Date.now()); return null; } // re-tenté plus tard
          }
        }
        const index = createTitleIndex(cached.names.map((n) => ({ key: titleKey(n), label: n, value: n })));
        index.names = new Set(cached.names);
        return index;
      })());
    }
    return indexes.get(system);
  }

  const imageUrl = (system, name) => `https://thumbnails.libretro.com/${encodeURIComponent(LIBRETRO[system])}/Named_Boxarts/${encodeURIComponent(name)}.png`;
  const fallbackUrl = (system, name) => `https://raw.githubusercontent.com/libretro-thumbnails/${LIBRETRO[system].replace(/ /g, '_')}/master/Named_Boxarts/${encodeURIComponent(name)}.png`;

  /**
   * Jaquette en ligne d'un jeu : { src, fallback } ou null (aucune ne correspond).
   * Liste de la console indisponible (hors ligne…) : undefined, pour réessayer plus tard.
   */
  async function online(game) {
    if (!LIBRETRO[game.system]) return null;
    const idx = await loadIndex(game.system);
    if (!idx) return undefined;
    // Nom de fichier No-Intro / Redump exact : cette image-là ; sinon le titre le plus proche
    const libretroName = game.base.replace(/[&*/:`<>?\\|"]/g, '_');
    const name = idx.names.has(libretroName) ? libretroName : idx.match([game.lookup, game.base])?.value;
    return name ? { src: imageUrl(game.system, name), fallback: fallbackUrl(game.system, name), title: name } : null;
  }

  /** Jaquette posée à côté de la ROM (miniature gardée en cache). */
  async function local(game) {
    const key = `thumb:${game.localCover}`;
    const cached = await store.big.get(key);
    if (cached) return { src: cached };
    try {
      const { src } = await native.Launcher.thumbnail({ uri: game.localCover, max: 360 });
      await store.big.set(key, src);
      return { src };
    } catch {
      return null;
    }
  }

  /** Jaquette d'un jeu, null si aucune, undefined si à réessayer. online = jaquettes en ligne autorisées (réglage). */
  async function find(game, { online: allowOnline = true } = {}) {
    if (game.localCover) {
      const l = await local(game);
      if (l) return l;
    }
    return allowOnline ? online(game) : null;
  }

  (root.LR = root.LR || {}).covers = {
    find,
    supported: (system) => !!LIBRETRO[system],
    lastError: () => lastError,
    async clear() {
      indexes.clear();
      failedAt.clear();
      lastError = null;
      await store.big.clearPrefix('covers:');
      await store.big.clearPrefix('thumb:');
    },
  };
})(window);

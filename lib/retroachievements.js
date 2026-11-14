// Succès RetroAchievements d'un jeu, affichés dans sa page.
// Les succès se débloquent dans l'émulateur (à connecter à ton compte) : ici on ne fait que les lire.
//
// Le site identifie un jeu par l'empreinte (MD5) de la ROM, pas par son nom :
//   1. on calcule l'empreinte pour les consoles à cartouche (voir hashRom) ;
//   2. on la cherche dans la liste des jeux de la console (API_GetGameList, gardée 7 jours sur disque) ;
//   3. sinon on retombe sur le titre (même clé de titre que la base de jaquettes).
// Il faut le pseudo et la clé Web API du compte (retroachievements.org > Réglages > Clés).
const fs = require('fs');
const path = require('path');
const crypto = require('crypto');
const { titleKey } = require('./coverdb');

const API = 'https://retroachievements.org/API';
const MEDIA = 'https://media.retroachievements.org';
const LIST_TTL = 7 * 24 * 3600 * 1000;
const PROGRESS_TTL = 5 * 60 * 1000;
const MAX_HASH_BYTES = 128 * 1024 * 1024;

// id de console du launcher -> id de console RetroAchievements
const RA_CONSOLES = {
  megadrive: 1, n64: 2, snes: 3, gb: 4, gba: 5, gbc: 6, nes: 7, mastersystem: 11, gamegear: 15,
  ps1: 12, ps2: 21, psp: 41, nds: 18, dreamcast: 40, gamecube: 16, wii: 19,
};

const md5 = (buf) => crypto.createHash('md5').update(buf).digest('hex');

/** Remet une ROM N64 dans l'ordre des octets « .z64 » (big-endian), celui que le site utilise. */
function n64ToBigEndian(buf) {
  const head = buf.readUInt32BE(0);
  if (head === 0x80371240) return buf; // z64
  const out = Buffer.from(buf);
  if (head === 0x37804012) { // v64 : octets échangés deux à deux
    for (let i = 0; i + 1 < out.length; i += 2) { out[i] = buf[i + 1]; out[i + 1] = buf[i]; }
    return out;
  }
  if (head === 0x40123780) { // n64 : mots de 4 octets inversés
    for (let i = 0; i + 3 < out.length; i += 4) { out[i] = buf[i + 3]; out[i + 1] = buf[i + 2]; out[i + 2] = buf[i + 1]; out[i + 3] = buf[i]; }
    return out;
  }
  return buf;
}

/** Nintendo DS : le site hache l'en-tête (0x160 octets), le code ARM9, le code ARM7 et l'icône (0xA00 octets). */
function hashNds(file) {
  if (path.extname(file).toLowerCase() !== '.nds') return null;
  const fd = fs.openSync(file, 'r');
  try {
    const head = Buffer.alloc(0x200);
    if (fs.readSync(fd, head, 0, 0x200, 0) < 0x200) return null;
    const read = (pos, len) => { const b = Buffer.alloc(len); fs.readSync(fd, b, 0, len, pos); return b; };
    const arm9 = [head.readUInt32LE(0x20), head.readUInt32LE(0x2c)];
    const arm7 = [head.readUInt32LE(0x30), head.readUInt32LE(0x3c)];
    const icon = head.readUInt32LE(0x68);
    if (arm9[1] > 16 * 1024 * 1024 || arm7[1] > 16 * 1024 * 1024) return null;
    return md5(Buffer.concat([head.subarray(0, 0x160), read(arm9[0], arm9[1]), read(arm7[0], arm7[1]), icon ? read(icon, 0xa00) : Buffer.alloc(0)]));
  } finally { fs.closeSync(fd); }
}

/** Empreinte de la ROM pour une console à cartouche, ou null si on ne sait pas (disques, archives...). */
function hashRom(file, system) {
  if (system === 'nds') return hashNds(file);
  const plain = ['gb', 'gbc', 'gba', 'megadrive', 'mastersystem', 'gamegear'];
  if (!['nes', 'snes', 'n64', ...plain].includes(system)) return null;
  const ext = path.extname(file).toLowerCase();
  if (['.zip', '.7z', '.smd'].includes(ext)) return null;
  const size = fs.statSync(file).size;
  if (size > MAX_HASH_BYTES || size === 0) return null;
  let buf = fs.readFileSync(file);
  if (system === 'nes' && buf.slice(0, 4).toString('latin1') === 'NES\x1a') buf = buf.subarray(16);
  if (system === 'snes' && buf.length % 8192 === 512) buf = buf.subarray(512);
  if (system === 'n64') buf = n64ToBigEndian(buf);
  return md5(buf);
}

function createRetroAchievements({ store, cacheDir, fetchImpl = fetch, now = Date.now }) {
  const memory = new Map(); // cache des progressions : id -> { at, data }

  const creds = () => {
    const c = store.data.retroAchievements || {};
    return c.user && c.key ? { user: c.user.trim(), key: c.key.trim() } : null;
  };

  async function getJson(endpoint, params) {
    const url = `${API}/${endpoint}?${new URLSearchParams(params)}`;
    const res = await fetchImpl(url);
    if (res.status === 401 || res.status === 403) throw new Error('Pseudo ou clé API refusés par RetroAchievements.');
    if (!res.ok) throw new Error(`RetroAchievements a répondu ${res.status}.`);
    return res.json();
  }

  /** Jeux de la console (avec succès et empreintes), lus sur disque s'ils ont moins de 7 jours. */
  async function gameList(raConsole, key) {
    const file = path.join(cacheDir, `ra-games-${raConsole}.json`);
    try {
      const cached = JSON.parse(fs.readFileSync(file, 'utf8'));
      if (now() - cached.at < LIST_TTL) return cached.games;
    } catch { /* pas de cache : on télécharge */ }
    const games = await getJson('API_GetGameList.php', { y: key, i: raConsole, f: 1, h: 1 });
    if (!Array.isArray(games)) throw new Error('Réponse inattendue de RetroAchievements (clé API invalide ?).');
    const slim = games.map((g) => ({ id: g.ID, title: g.Title, hashes: (g.Hashes || []).map((h) => String(h).toLowerCase()) }));
    fs.mkdirSync(cacheDir, { recursive: true });
    fs.writeFileSync(file, JSON.stringify({ at: now(), games: slim }));
    return slim;
  }

  // Noms français des jeux les plus courants -> nom du site (qui est en anglais)
  const ALIASES = [
    [/rom helio/g, ''], [/vert feuille/g, 'leafgreen'], [/rouge feu/g, 'firered'], [/emeraude/g, 'emerald'],
    [/rubis/g, 'ruby'], [/saphir/g, 'sapphire'], [/version noire 2/g, 'black 2'], [/version blanche 2/g, 'white 2'],
    [/version noire/g, 'black'], [/version blanche/g, 'white'], [/version platine/g, 'platinum'],
    [/version diamant/g, 'diamond'], [/version perle/g, 'pearl'], [/or heartgold/g, 'heartgold'], [/argent soulsilver/g, 'soulsilver'],
    [/version or/g, 'gold'], [/version argent/g, 'silver'], [/version rouge/g, 'red'], [/version bleue?/g, 'blue'], [/version jaune/g, 'yellow'],
    [/version cristal/g, 'crystal'],
  ];
  const aliased = (name) => {
    let n = String(name).normalize('NFD').replace(/[̀-ͯ]/g, '').toLowerCase();
    for (const [re, to] of ALIASES) n = n.replace(re, to);
    return n;
  };
  const words = (name) => new Set(titleKey(aliased(name)).split(' ').filter((w) => w && w !== 'version'));

  /** Même jeu à quelques mots près (« Pokemon FireRed » ~ « Pokemon FireRed Version »), l'écart le plus petit gagne. */
  function fuzzyTitle(list, names) {
    let best = null;
    for (const name of names) {
      const a = words(name);
      if (a.size < 2) continue;
      for (const g of list) {
        const b = words(g.title.replace(/^~[^~]*~\s*/, ''));
        const [small, big] = a.size <= b.size ? [a, b] : [b, a];
        if (![...small].every((w) => big.has(w))) continue;
        const gap = big.size - small.size;
        if (gap <= 2 && (!best || gap < best.gap)) best = { game: g, gap };
      }
    }
    return best && best.game;
  }

  function matchGame(list, hash, names) {
    if (hash) {
      const byHash = list.find((g) => g.hashes.includes(hash));
      if (byHash) return { game: byHash, by: 'hash' };
    }
    const keys = names.map(titleKey).filter(Boolean);
    const byTitle = list.find((g) => keys.includes(titleKey(g.title.replace(/^~[^~]*~\s*/, ''))));
    if (byTitle) return { game: byTitle, by: 'title' };
    const fuzzy = fuzzyTitle(list, names);
    return fuzzy ? { game: fuzzy, by: 'title' } : null;
  }

  function normalize(raw) {
    const list = Object.values(raw.Achievements || {}).sort((a, b) => a.DisplayOrder - b.DisplayOrder || a.ID - b.ID);
    const achievements = list.map((a) => ({
      id: a.ID, title: a.Title, description: a.Description, points: a.Points,
      awarded: Number(a.NumAwarded) || 0, // nombre de joueurs qui l'ont obtenu
      earned: a.DateEarned || null, hardcore: a.DateEarnedHardcore || null,
      badge: `${MEDIA}/Badge/${a.BadgeName}${a.DateEarned ? '' : '_lock'}.png`,
    }));
    return {
      id: raw.ID, title: raw.Title,
      icon: raw.ImageIcon ? `${MEDIA}${raw.ImageIcon}` : null,
      total: achievements.length,
      earned: achievements.filter((a) => a.earned).length,
      points: achievements.reduce((t, a) => t + a.points, 0),
      earnedPoints: achievements.filter((a) => a.earned).reduce((t, a) => t + a.points, 0),
      url: `https://retroachievements.org/game/${raw.ID}`,
      achievements,
    };
  }

  return {
    hasCredentials: () => !!creds(),

    /**
     * { status: 'nocreds' | 'unsupported' | 'nogame' | 'error' | 'ok', ... }
     * game = { path, file, name, system }
     */
    async forGame(game) {
      const c = creds();
      if (!c) return { status: 'nocreds' };
      const raConsole = RA_CONSOLES[game.system];
      if (!raConsole) return { status: 'unsupported' };
      try {
        let hash = null;
        try { hash = hashRom(game.path, game.system); } catch { /* illisible : on cherchera par titre */ }
        const list = await gameList(raConsole, c.key);
        const base = path.basename(game.file, path.extname(game.file));
        // Titre officiel d'abord (jeu identifié par son contenu), puis le nom du fichier et le nom affiché
        const canon = game.ident?.by && game.ident.by !== 'guess' ? game.ident.title : null;
        const found = matchGame(list, hash, [canon, base, game.name].filter(Boolean));
        if (!found) return { status: 'nogame' };
        const cached = memory.get(found.game.id);
        let data = cached && now() - cached.at < PROGRESS_TTL ? cached.data : null;
        if (!data) {
          data = normalize(await getJson('API_GetGameInfoAndUserProgress.php', { y: c.key, u: c.user, g: found.game.id }));
          memory.set(found.game.id, { at: now(), data });
        }
        return { status: 'ok', by: found.by, ...data };
      } catch (err) {
        return { status: 'error', error: err.message };
      }
    },

    /** Vérifie le pseudo et la clé (appelé depuis les réglages). */
    async test(user, key) {
      try {
        const r = await getJson('API_GetUserProfile.php', { y: key.trim(), u: user.trim() });
        if (!r || !r.User) return { ok: false, error: 'Compte introuvable.' };
        return { ok: true, user: r.User, points: r.TotalPoints };
      } catch (err) {
        return { ok: false, error: err.message };
      }
    },

    forget() { memory.clear(); },
  };
}

module.exports = { createRetroAchievements, hashRom, n64ToBigEndian, RA_CONSOLES };

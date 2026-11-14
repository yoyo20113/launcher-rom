// Identification des jeux : quel jeu est vraiment dans chaque fichier, et avec quelle certitude.
//
// Du plus sûr au moins sûr :
//   1. choix de l'utilisateur (« Ce n'est pas le bon jeu ? »)            by: 'manual'
//   2. empreinte CRC32 / SHA-1 du contenu, dans les listes No-Intro / Redump by: 'crc'
//   3. code du jeu lu dans l'en-tête (GALE, SLUS-00708, id de titre Switch) by: 'serial' | 'id'
//   4. nom de fichier (ou titre lu dans la ROM) identique à un titre officiel by: 'name'
//   5. nom ressemblant à un titre officiel : à vérifier                      by: 'guess'
//   6. rien                                                                  by: null
//
// Ce qu'on lit dans les fichiers (romid.js) est gardé dans le cache, par fichier (taille + date) :
// seuls les fichiers nouveaux ou modifiés sont relus. Le scan (synchrone) n'utilise que le cache ;
// prepare() lit les fichiers manquants et télécharge les listes officielles, en tâche de fond.
const fs = require('fs');
const path = require('path');
const { readRomInfo } = require('./romid');

const VERSION = 1;
const SURE = new Set(['manual', 'crc', 'serial', 'id', 'name']);
const tick = () => new Promise((r) => setImmediate(r));

function createIdentifier({ store, cacheDir, gamedb, readInfo = readRomInfo }) {
  const file = path.join(cacheDir, 'romid.json');
  let cache = { v: VERSION, files: {} };
  try {
    const c = JSON.parse(fs.readFileSync(file, 'utf8'));
    if (c.v === VERSION && c.files) cache = c;
  } catch { /* pas encore de cache */ }
  let dirty = false;

  const save = () => {
    if (!dirty) return;
    try {
      fs.mkdirSync(cacheDir, { recursive: true });
      fs.writeFileSync(`${file}.part`, JSON.stringify(cache));
      fs.renameSync(`${file}.part`, file);
      dirty = false;
    } catch { /* disque plein, droits : on réessaiera au prochain enregistrement */ }
  };

  const manual = () => store.data.identity || {};
  const stamp = (p) => {
    try {
      const s = fs.statSync(p);
      return { size: s.size, mtime: Math.round(s.mtimeMs) };
    } catch {
      return null;
    }
  };

  /** Ce qu'on sait du contenu du fichier, s'il n'a pas changé depuis la dernière lecture. */
  function infoOf(game) {
    const e = cache.files[game.path];
    if (!e || e.system !== game.system) return null;
    const st = stamp(game.path);
    return st && st.size === e.size && st.mtime === e.mtime ? e.info : null;
  }

  /** { title, by } du jeu (voir l'en-tête), ou null si la liste de sa console n'est pas encore là. */
  function identityOf(game) {
    const m = manual()[game.path];
    if (m !== undefined) return { title: m || null, by: 'manual' };
    const db = gamedb.get(game.system);
    if (!db) return null;
    const info = infoOf(game) || {};
    const found = (title, by) => (title ? { title, by } : null);
    const byContent = found(db.byCrc(info.crc) || db.byCrc(info.crcAlt) || db.bySha1(info.sha1), 'crc')
      || found(db.bySerial(info.serial), 'serial')
      || found(db.byId(info.titleId) || db.byShort(info.shortName), 'id');
    if (byContent) return byContent;
    if (game.system === 'arcade') return { title: null, by: null }; // nom court inconnu : pas de recherche par nom
    // Nom : exact d'après le nom du fichier, celui dans l'archive ou un titre lu dans la ROM ; sinon ressemblant
    const fileNames = [game.lookup, info.inner, game.base].filter(Boolean);
    const exact = db.matchName([...fileNames, ...(info.hints || [])], { approx: false });
    if (exact) return { title: exact.title, by: 'name' };
    const guess = db.matchName(fileNames);
    return guess ? { title: guess.title, by: 'guess', how: guess.how } : { title: null, by: null };
  }

  const missing = (games) => games.filter((g) => manual()[g.path] === undefined && !infoOf(g));
  const staleSystems = (games) => [...new Set(games.map((g) => g.system))].filter((s) => gamedb.stale(s));

  return {
    identityOf,
    isSure: (id) => !!id && SURE.has(id.by) && !!id.title,

    /** Reste-t-il des fichiers à lire ou des listes à télécharger ? */
    needsWork: (games) => missing(games).length > 0 || staleSystems(games).length > 0,

    /**
     * Lit les fichiers pas encore vus et télécharge les listes manquantes.
     * onProgress({ done, total }) ; renvoie true si de nouvelles informations sont arrivées.
     */
    async prepare(games, onProgress = () => {}) {
      const systems = staleSystems(games);
      const todo = missing(games);
      const total = systems.length + todo.length;
      let done = 0;
      let changed = false;
      for (const s of systems) {
        const before = gamedb.get(s);
        const db = await gamedb.ensure(s);
        if (db && db !== before) changed = true;
        onProgress({ done: ++done, total });
      }
      for (const g of todo) {
        const st = stamp(g.path);
        if (st) {
          const info = await readInfo(g.path, g.system);
          cache.files[g.path] = { ...st, system: g.system, info };
          dirty = true;
          changed = true;
        }
        onProgress({ done: ++done, total });
        if (done % 25 === 0) save();
        await tick(); // laisse passer les messages de l'interface entre deux fichiers
      }
      // Fichiers supprimés ou déplacés : on oublie ce qu'on en savait
      const live = new Set(games.map((g) => g.path));
      for (const p of Object.keys(cache.files)) {
        if (!live.has(p) && !fs.existsSync(p)) { delete cache.files[p]; dirty = true; }
      }
      save();
      return changed;
    },

    /** Titre choisi à la main ; '' = « aucun de ceux-là » (le nom du fichier reste) ; null = détection automatique. */
    choose(gamePath, title) {
      const identity = { ...manual() };
      if (title == null) delete identity[gamePath];
      else identity[gamePath] = String(title);
      store.update({ identity });
    },

    /** Titres officiels d'une console pour une recherche (vide si sa liste n'est pas téléchargée). */
    search(system, query) {
      return gamedb.get(system)?.search(query) || [];
    },

    flush: save,
  };
}

module.exports = { createIdentifier, SURE };

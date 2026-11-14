// Base de jaquettes fournie avec le launcher (dossier `jaquettes/`, construit par scripts/fetch-covers.js).
//
//   jaquettes/<console>/index.json   { keys: { <clé de titre>: <fichier> }, ids: { <id>: <fichier> } }
//   jaquettes/<console>/<fichier>.jpg
//
// La jaquette d'une ROM est retrouvée à partir de son nom de fichier :
//   1. identifiant exact : id de titre Switch [0100…000] dans le nom, nom court d'un zip arcade (sf2ce)
//   2. clé de titre : nom sans tags (USA) [!], sans accents, ponctuation, « the », « & »/« and »…
//   3. clé approchée : titre le plus ressemblant de la console, s'il ressemble assez (lib/titlematch.js).
const fs = require('fs');
const path = require('path');
const { titleKey, candidateKeys, createTitleIndex } = require('./titlematch');

const DEFAULT_DIR = path.join(__dirname, '..', 'jaquettes');

/** Id de titre Switch de base dans un nom de fichier « Jeu [0100ABCD12345000][v0].nsp ». Mises à jour / DLC -> id du jeu de base. */
function switchTitleId(name) {
  const m = String(name).match(/\b(0100[0-9a-f]{9})[0-9a-f]{3}\b/i);
  return m ? `${m[1]}000`.toUpperCase() : null;
}

function createCoverDb(dir = DEFAULT_DIR) {
  const systems = new Map(); // id -> { keys, ids, index }
  const memo = new Map(); // "console|nom" -> chemin | null

  // Une console sans base est re-tentée au scan suivant (base construite pendant que l'app tourne)
  const load = (system) => {
    if (systems.has(system)) return systems.get(system);
    try {
      const idx = JSON.parse(fs.readFileSync(path.join(dir, system, 'index.json'), 'utf8'));
      const keys = idx.keys || {};
      // L'index est rangé du plus diffusé au moins diffusé : à égalité, le plus diffusé l'emporte
      const db = { keys, ids: idx.ids || {}, index: createTitleIndex(Object.entries(keys).map(([key, f]) => ({ key, label: f, value: f }))) };
      systems.set(system, db);
      return db;
    } catch {
      return null;
    }
  };

  const file = (system, f) => {
    const full = path.join(dir, system, f);
    return fs.existsSync(full) ? full : null;
  };

  function lookup(db, system, base) {
    const id = system === 'switch' ? switchTitleId(base) : system === 'arcade' ? base.toLowerCase() : null;
    if (id && db.ids[id]) return file(system, db.ids[id]);
    const found = db.index.match(base);
    return found ? file(system, found.value) : null;
  }

  return {
    dir,
    titleKey,

    /** Chemin de la jaquette d'une ROM (nom de fichier sans extension, ou titre officiel), ou null. */
    find(system, base) {
      const db = load(system);
      if (!db) return null;
      const k = `${system}|${base}`;
      if (!memo.has(k)) memo.set(k, lookup(db, system, base));
      return memo.get(k);
    },

    /** Jaquette d'un titre officiel (nom No-Intro / Redump) : clé exacte seulement, jamais approchée. */
    exact(system, title) {
      const db = load(system);
      const k = db && titleKey(title);
      return k && db.keys[k] ? file(system, db.keys[k]) : null;
    },

    /** Jaquette d'après un identifiant (id de titre Switch, nom court arcade). */
    byId(system, id) {
      const db = load(system);
      return db && id && db.ids[id] ? file(system, db.ids[id]) : null;
    },

    /** Titres Switch connus de la base : id -> nom (tiré du nom de l'image « Nom [id].jpg »). */
    idTitles(system) {
      const db = load(system);
      if (!db) return {};
      return Object.fromEntries(Object.entries(db.ids).map(([id, f]) => [id, f.replace(/\s*\[[^\]]*\]\.\w+$|\.\w+$/, '').replace(/_ /g, ': ')]));
    },

    /** Consoles qui ont une base de jaquettes. */
    available() {
      try {
        return fs.readdirSync(dir).filter((s) => fs.existsSync(path.join(dir, s, 'index.json')));
      } catch {
        return [];
      }
    },
  };
}

module.exports = { createCoverDb, titleKey, candidateKeys, switchTitleId, DEFAULT_DIR };

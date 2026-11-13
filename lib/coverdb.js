// Base de jaquettes fournie avec le launcher (dossier `jaquettes/`, construit par scripts/fetch-covers.js).
//
//   jaquettes/<console>/index.json   { keys: { <clé de titre>: <fichier> }, ids: { <id>: <fichier> } }
//   jaquettes/<console>/<fichier>.jpg
//
// La jaquette d'une ROM est retrouvée à partir de son nom de fichier :
//   1. identifiant exact : id de titre Switch [0100…000] dans le nom, nom court d'un zip arcade (sf2ce)
//   2. clé de titre : nom sans tags (USA) [!], sans accents, ponctuation, « the », « & »/« and »…
//   3. clé approchée : titre le plus ressemblant de la console, s'il ressemble assez.
const fs = require('fs');
const path = require('path');

const DEFAULT_DIR = path.join(__dirname, '..', 'jaquettes');

// Chiffres romains -> arabes (sauf « x » et « i », trop souvent des lettres : Mega Man X, Ys I…)
const ROMAN = { ii: '2', iii: '3', iv: '4', v: '5', vi: '6', vii: '7', viii: '8', ix: '9', xi: '11', xii: '12', xiii: '13', xiv: '14', xv: '15' };
const STOP = new Set(['the', 'and', 'a', 'an']);

/** Clé de comparaison d'un titre : « Legend of Zelda, The - A Link to the Past (USA) » -> « legend of zelda link to past ». */
function titleKey(name) {
  return String(name)
    .replace(/\s*[\(\[][^\)\]]*[\)\]]/g, ' ')
    .normalize('NFD').replace(/[̀-ͯ]/g, '')
    .toLowerCase()
    .replace(/['’`´]/g, '')
    .replace(/[^a-z0-9]+/g, ' ')
    .split(' ')
    .filter((w) => w && !STOP.has(w))
    .map((w) => ROMAN[w] || w)
    .join(' ');
}

/** Id de titre Switch de base dans un nom de fichier « Jeu [0100ABCD12345000][v0].nsp ». Mises à jour / DLC -> id du jeu de base. */
function switchTitleId(name) {
  const m = String(name).match(/\b(0100[0-9a-f]{9})[0-9a-f]{3}\b/i);
  return m ? `${m[1]}000`.toUpperCase() : null;
}

// Ressemblance de deux clés (Dice sur les paires de lettres), 0..1
function bigrams(s) {
  const t = s.replace(/ /g, '');
  const out = new Map();
  for (let i = 0; i < t.length - 1; i++) {
    const b = t.slice(i, i + 2);
    out.set(b, (out.get(b) || 0) + 1);
  }
  return { map: out, size: Math.max(t.length - 1, 0) };
}
function dice(a, b) {
  if (!a.size || !b.size) return 0;
  let common = 0;
  for (const [g, n] of a.map) common += Math.min(n, b.map.get(g) || 0);
  return (2 * common) / (a.size + b.size);
}
const FUZZY_MIN = 0.86;

function createCoverDb(dir = DEFAULT_DIR) {
  const systems = new Map(); // id -> { keys, ids, grams }
  const memo = new Map(); // "console|nom" -> chemin | null

  // Une console sans base est re-tentée au scan suivant (base construite pendant que l'app tourne)
  const load = (system) => {
    if (systems.has(system)) return systems.get(system);
    try {
      const idx = JSON.parse(fs.readFileSync(path.join(dir, system, 'index.json'), 'utf8'));
      const db = { keys: idx.keys || {}, ids: idx.ids || {}, grams: null };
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

  const fuzzy = (db, key) => {
    db.grams ||= Object.keys(db.keys).map((k) => [k, bigrams(k)]);
    const g = bigrams(key);
    let best = null;
    let score = 0;
    for (const [k, kg] of db.grams) {
      // Écart de longueur trop grand : inutile de comparer
      if (Math.abs(kg.size - g.size) > Math.max(kg.size, g.size) * 0.3) continue;
      const s = dice(g, kg);
      if (s > score) { score = s; best = k; }
    }
    return score >= FUZZY_MIN ? best : null;
  };

  return {
    dir,
    titleKey,

    /** Chemin de la jaquette d'une ROM (nom de fichier sans extension), ou null. */
    find(system, base) {
      const db = load(system);
      if (!db) return null;
      const k = `${system}|${base}`;
      if (!memo.has(k)) memo.set(k, lookup(db, system, base));
      return memo.get(k);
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

  function lookup(db, system, base) {
    const id = system === 'switch' ? switchTitleId(base) : system === 'arcade' ? base.toLowerCase() : null;
    if (id && db.ids[id]) return file(system, db.ids[id]);
    const key = titleKey(base);
    if (!key) return null;
    if (db.keys[key]) return file(system, db.keys[key]);
    const near = fuzzy(db, key) || partial(db, key);
    return near ? file(system, db.keys[near]) : null;
  }

  // Nom abrégé : « pokemon red » -> « pokemon red version », « zelda ocarina of time » -> « legend of zelda ocarina of time ».
  // Tous les mots de la ROM doivent figurer dans le titre, avec au plus 3 mots en plus ; ex æquo = trop ambigu.
  function partial(db, key) {
    const words = key.split(' ');
    if (words.length < 2) return null;
    db.words ||= Object.keys(db.keys).map((k) => [k, new Set(k.split(' '))]);
    let best = null;
    let extra = Infinity;
    let tie = false;
    for (const [k, set] of db.words) {
      const more = set.size - words.length;
      if (more < 1 || more > 3 || more > extra || !words.every((w) => set.has(w))) continue;
      if (more === extra) tie = true;
      else { best = k; extra = more; tie = false; }
    }
    return tie ? null : best;
  }
}

module.exports = { createCoverDb, titleKey, switchTitleId, DEFAULT_DIR };

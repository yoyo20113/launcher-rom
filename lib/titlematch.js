// Comparaison de titres de jeux, partagée par tout le launcher (jaquettes, base des jeux, succès, triches).
//
//   titleKey("Legend of Zelda, The - A Link to the Past (USA)") -> « legend of zelda link to past »
//   candidateKeys(nom de ROM) : clés à essayer, de la plus fidèle à la plus nettoyée
//   createTitleIndex(entrées) : recherche d'un nom dans une liste de titres, exacte puis approchée
//
// La recherche approchée ne sert qu'en dernier recours : un jeu reconnu par son contenu (empreinte, numéro
// de série) n'y passe jamais (voir identify.js).

// Chiffres romains -> arabes (sauf « x » et « i », trop souvent des lettres : Mega Man X, Ys I…)
const ROMAN = { ii: '2', iii: '3', iv: '4', v: '5', vi: '6', vii: '7', viii: '8', ix: '9', xi: '11', xii: '12', xiii: '13', xiv: '14', xv: '15' };
const STOP = new Set(['the', 'and', 'a', 'an']);

const stripTags = (s) => String(s).replace(/\s*[\(\[][^\)\]]*[\)\]]/g, ' ');
const deaccent = (s) => String(s).normalize('NFD').replace(/[̀-ͯ]/g, '');

/** Clé de comparaison d'un titre : sans étiquettes (USA) [!], accents, ponctuation, articles ; chiffres romains en chiffres. */
function titleKey(name) {
  return deaccent(stripTags(name))
    .toLowerCase()
    .replace(/['’`´]/g, '')
    .replace(/[^a-z0-9]+/g, ' ')
    .split(' ')
    .filter((w) => w && !STOP.has(w))
    .map((w) => ROMAN[w] || w)
    .join(' ');
}

// Bruit des noms de ROMs téléchargées : version, DLC inclus, région, format, « ROM »…
const NOISE = [
  /\bv\d+(?:\.\d+)+\b|\bv\d{3,}\b/gi,
  /\bincl\.?\s.*?\b(?:dlcs?|updates?|upd)\b/gi,
  /\b(?:eur|usa|jpn|pal|ntsc|multi\d*)\b/gi,
  /\b(?:super)?(?:xci|nsp|nsz|xcz)\b/gi,
  /\b(?:rom|update|dlcs?)\b/gi,
];

/**
 * Clés à essayer pour une ROM, de la plus fidèle à la plus nettoyée :
 * nom complet, sans le bruit, puis sans la signature finale (« Jeu - ROM Hélio », « Jeu … - Nufan »)
 * quand elle fait au plus 2 mots.
 */
function candidateKeys(base) {
  const tagless = stripTags(base);
  const denoise = (s) => NOISE.reduce((acc, re) => acc.replace(re, ' '), s);
  const out = [titleKey(base), titleKey(denoise(tagless))];
  const m = tagless.match(/^(.*\S)\s+-\s+([^-]+)$/);
  if (m && m[2].trim().split(/\s+/).length <= 2) out.push(titleKey(denoise(m[1])));
  return [...new Set(out.filter(Boolean))];
}

/** Sigles d'un titre : « The Legend of Zelda_ Breath of the Wild » -> tloz, lozbotw, botw… */
function acronymsOf(title) {
  const t = stripTags(String(title).replace(/\.\w{2,4}$/, ''));
  const parts = [t, ...t.split(/\s+-\s+|[_:–]\s*/)];
  const set = new Set();
  for (const p of parts) {
    const words = deaccent(p).toLowerCase().replace(/['’.]/g, '').split(/[^a-z0-9]+/).filter(Boolean);
    const ini = (ws) => ws.map((w) => (/^\d+$/.test(w) ? w : w[0])).join('');
    if (words.length >= 2) set.add(ini(words));
    const noArticle = words.filter((w) => !STOP.has(w));
    if (noArticle.length >= 2) set.add(ini(noArticle));
  }
  return set;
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
// Numéros d'un titre : « Donkey Kong Country 2 » n'est jamais « Donkey Kong Country » (ni l'inverse)
const numbers = (key) => key.split(' ').filter((w) => /\d/.test(w)).sort().join(' ');

/**
 * Index de recherche sur une liste de titres.
 * entries : [{ key, label, value }] rangées par priorité (à égalité, la première gagne).
 *   key   = titleKey du titre ; label = titre lisible (sert aux sigles) ; value = ce qu'on renvoie.
 * Une clé déjà vue garde sa première valeur.
 */
function createTitleIndex(entries) {
  const byKey = new Map();
  const labels = new Map();
  for (const e of entries) {
    if (!e.key || byKey.has(e.key)) continue;
    byKey.set(e.key, e.value);
    labels.set(e.key, e.label ?? e.key);
  }
  const keys = [...byKey.keys()];
  let grams = null;
  let words = null;
  let flat = null;
  let acronyms = null;

  // Très ressemblant (faute de frappe, mot collé)
  const fuzzy = (key) => {
    grams ||= keys.map((k) => [k, bigrams(k), numbers(k)]);
    const g = bigrams(key);
    const num = numbers(key);
    let best = null;
    let score = 0;
    for (const [k, kg, kn] of grams) {
      if (kn !== num) continue;
      // Écart de longueur trop grand : inutile de comparer
      if (Math.abs(kg.size - g.size) > Math.max(kg.size, g.size) * 0.3) continue;
      const s = dice(g, kg);
      if (s > score) { score = s; best = k; }
    }
    return score >= FUZZY_MIN ? best : null;
  };

  // Nom abrégé : « pokemon red » -> « pokemon red version », « zelda ocarina of time » -> « legend of zelda ocarina of time ».
  // Tous les mots de la ROM doivent figurer dans le titre, avec au plus 3 mots en plus ; ex æquo = trop ambigu.
  const partial = (key) => {
    const ws = key.split(' ');
    if (ws.length < 2) return null;
    words ||= keys.map((k) => [k, new Set(k.split(' '))]);
    let best = null;
    let extra = Infinity;
    let tie = false;
    for (const [k, set] of words) {
      const more = set.size - ws.length;
      if (more < 1 || more > 3 || more > extra || !ws.every((w) => set.has(w))) continue;
      if (more === extra) tie = true;
      else { best = k; extra = more; tie = false; }
    }
    return tie ? null : best;
  };

  // Début de titre : « cadence of hyrule » -> « cadence of hyrule crypt of necrodancer… ». Le premier de la liste l'emporte.
  const prefix = (key) => (key.split(' ').length < 2 ? null : keys.find((k) => k.startsWith(`${key} `)) || null);

  // Mots collés : « leafgreen » = « leaf green »
  const glued = (key) => {
    flat ||= new Map(keys.map((k) => [k.replace(/ /g, ''), k]).reverse());
    return flat.get(key.replace(/ /g, '')) || null;
  };

  // Sigle : « ssbu » -> Super Smash Bros. Ultimate, « botw » -> … Breath of the Wild, « mk8d » -> Mario Kart 8 Deluxe.
  const acronym = (key) => {
    if (!/^(?=.*[a-z])[a-z0-9]{3,6}$/.test(key)) return null;
    acronyms ||= keys.map((k) => [k, acronymsOf(labels.get(k))]);
    return acronyms.find(([, set]) => set.has(key))?.[0] || null;
  };

  const hit = (k, how) => (k ? { key: k, value: byKey.get(k), how } : null);

  return {
    size: keys.length,
    has: (key) => byKey.has(key),
    get: (key) => byKey.get(key),

    /** Clé exacte (ou mots collés) d'un des noms donnés : { key, value, how: 'exact' } ou null. */
    exact(names) {
      for (const n of [].concat(names)) {
        for (const k of candidateKeys(n)) {
          if (byKey.has(k)) return hit(k, 'exact');
          const g = glued(k);
          if (g) return hit(g, 'exact');
        }
      }
      return null;
    },

    /**
     * Meilleur titre pour un nom de ROM : exact, sinon approché (how: 'fuzzy' | 'partial' | 'prefix' | 'acronym').
     * names : un nom ou plusieurs (essayés dans l'ordre).
     */
    match(names) {
      const list = [].concat(names).filter(Boolean);
      const ex = this.exact(list);
      if (ex) return ex;
      for (const n of list) {
        const ks = candidateKeys(n);
        for (const k of ks) {
          const f = fuzzy(k);
          if (f) return hit(f, 'fuzzy');
          const p = partial(k);
          if (p) return hit(p, 'partial');
          const x = prefix(k);
          if (x) return hit(x, 'prefix');
        }
        for (const k of ks) {
          const a = acronym(k);
          if (a) return hit(a, 'acronym');
        }
      }
      return null;
    },

    /** Recherche libre (fenêtre « Ce n'est pas le bon jeu ? ») : titres qui contiennent tous les mots, les plus proches d'abord. */
    search(query, limit = 40) {
      const q = titleKey(query);
      if (!q) return [];
      const ws = q.split(' ');
      const out = [];
      for (const k of keys) {
        const kw = k.split(' ');
        if (!ws.every((w) => kw.some((x) => x.startsWith(w)))) continue;
        const score = (k === q ? 0 : k.startsWith(q) ? 1 : 2) + (kw.length - ws.length) * 0.01;
        out.push([score, k]);
      }
      if (!out.length) {
        const f = fuzzy(q);
        if (f) out.push([3, f]);
      }
      return out.sort((a, b) => a[0] - b[0]).slice(0, limit).map(([, k]) => ({ key: k, value: byKey.get(k) }));
    },
  };
}

module.exports = { titleKey, candidateKeys, acronymsOf, createTitleIndex, stripTags, deaccent };

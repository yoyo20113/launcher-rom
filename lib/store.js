// Stockage de la configuration : un seul écrivain physique pour config.json.
// Seam : l'adapter (fichier en production, mémoire dans les tests).
const fs = require('fs');
const path = require('path');

function fileAdapter(file) {
  return {
    load() {
      try {
        return JSON.parse(fs.readFileSync(file, 'utf8'));
      } catch {
        return {};
      }
    },
    save(data) {
      fs.mkdirSync(path.dirname(file), { recursive: true });
      fs.writeFileSync(file, JSON.stringify(data, null, 2), 'utf8');
    },
  };
}

function memoryAdapter(initial = {}) {
  let saved = structuredClone(initial);
  return {
    load: () => structuredClone(saved),
    save: (data) => { saved = structuredClone(data); },
    get saved() { return saved; },
  };
}

/**
 * `data` est l'objet vivant (même référence pendant toute la vie du store).
 * update(patch)               fusionne et écrit tout de suite.
 * update(patch, { defer })    fusionne et écrit après `delay` ms (saisie au clavier).
 * flush()                     écrit ce qui est en attente.
 */
function createStore(adapter, defaults = {}, { delay = 300 } = {}) {
  const data = { ...structuredClone(defaults), ...adapter.load() };
  let timer = null;

  const flush = () => {
    clearTimeout(timer);
    timer = null;
    adapter.save(data);
  };

  return {
    data,
    update(patch = {}, { defer = false } = {}) {
      Object.assign(data, patch);
      if (!defer) return flush();
      clearTimeout(timer);
      timer = setTimeout(flush, delay);
    },
    flush,
  };
}

module.exports = { createStore, fileAdapter, memoryAdapter };

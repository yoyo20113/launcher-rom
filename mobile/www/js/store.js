// Stockage de l'app :
//   - réglages, favoris, historique : localStorage (petits, lus au démarrage)
//   - bibliothèque scannée, listes de jaquettes, miniatures : IndexedDB (gros)
// Tout est protégé : un stockage indisponible (navigation privée…) ne bloque jamais l'interface.
(function (root) {
  const PREFIX = 'lr.';

  const local = {
    get(key, def) {
      try {
        const v = root.localStorage.getItem(PREFIX + key);
        return v == null ? def : JSON.parse(v);
      } catch {
        return def;
      }
    },
    set(key, value) {
      try { root.localStorage.setItem(PREFIX + key, JSON.stringify(value)); } catch { /* plein ou bloqué */ }
    },
  };

  let dbPromise = null;
  const memory = new Map();
  function db() {
    if (!dbPromise) {
      dbPromise = new Promise((resolve) => {
        try {
          const req = root.indexedDB.open('launcher-rom', 1);
          req.onupgradeneeded = () => req.result.createObjectStore('kv');
          req.onsuccess = () => resolve(req.result);
          req.onerror = () => resolve(null);
        } catch {
          resolve(null);
        }
      });
    }
    return dbPromise;
  }
  const tx = async (mode, fn) => {
    const d = await db();
    if (!d) return null;
    return new Promise((resolve) => {
      try {
        const t = d.transaction('kv', mode);
        const req = fn(t.objectStore('kv'));
        t.oncomplete = () => resolve(req?.result ?? null);
        t.onerror = () => resolve(null);
      } catch {
        resolve(null);
      }
    });
  };

  const big = {
    async get(key) {
      if (memory.has(key)) return memory.get(key);
      const v = await tx('readonly', (s) => s.get(key));
      return v ?? null;
    },
    async set(key, value) {
      memory.set(key, value);
      await tx('readwrite', (s) => s.put(value, key));
    },
    async del(key) {
      memory.delete(key);
      await tx('readwrite', (s) => s.delete(key));
    },
    async clearPrefix(prefix) {
      for (const k of [...memory.keys()]) if (k.startsWith(prefix)) memory.delete(k);
      await tx('readwrite', (s) => s.delete(IDBKeyRange.bound(prefix, `${prefix}￿`)));
    },
  };

  (root.LR = root.LR || {}).store = { local, big };
})(window);

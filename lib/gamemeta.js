// Personnalisation d'un jeu : nom affiché et image, rangés dans config.overrides[chemin de la ROM].
// Le fichier de la ROM n'est jamais touché ; l'image choisie est copiée dans le dossier de données du launcher.
const fs = require('fs');
const path = require('path');
const crypto = require('crypto');
const { pathToFileURL } = require('url');

const STATUSES = ['todo', 'playing', 'done', 'dropped'];
const IMAGE_EXT = new Set(['.png', '.jpg', '.jpeg', '.webp']);

function createGameMeta(store, coversDir) {
  const d = store.data;
  d.overrides ||= {};
  d.favorites ||= {};
  d.gameState ||= {}; // chemin de la ROM -> { status, rating }
  d.collections ||= {}; // nom de la collection -> [chemins de ROMs]
  d.versionChoice ||= {}; // groupe de versions d'un jeu -> chemin de la version toujours lancée
  const persist = () => store.update({ overrides: d.overrides });
  const entry = (gamePath) => (d.overrides[gamePath] ||= {});
  const prune = (gamePath) => {
    const o = d.overrides[gamePath];
    if (o && !o.name && !o.cover) delete d.overrides[gamePath];
  };
  const dropCoverFile = (o) => {
    if (o?.coverFile) fs.rmSync(o.coverFile, { force: true });
  };

  const persistState = () => store.update({ gameState: d.gameState });
  const persistCollections = () => store.update({ collections: d.collections });
  const cleanName = (name) => String(name || '').trim().replace(/\s+/g, ' ').slice(0, 40);
  const nameTaken = (name, except) => Object.keys(d.collections).some((n) => n !== except && n.toLowerCase() === name.toLowerCase());

  return {
    /** Statut d'un jeu (STATUSES) ; '' pour l'effacer. */
    setStatus(gamePath, status) {
      if (status && !STATUSES.includes(status)) throw new Error(`Statut inconnu : ${status}`);
      const o = (d.gameState[gamePath] ||= {});
      if (status) o.status = status; else delete o.status;
      if (!o.status && !o.rating && !o.notes) delete d.gameState[gamePath];
      persistState();
    },

    /** Notes libres sur un jeu (texte vide : effacées). */
    setNotes(gamePath, text) {
      const t = String(text ?? '').slice(0, 20000);
      const o = (d.gameState[gamePath] ||= {});
      if (t.trim()) o.notes = t; else delete o.notes;
      if (!o.status && !o.rating && !o.notes) delete d.gameState[gamePath];
      persistState();
    },

    /** Version à lancer sans demander (chemin vide : redemander à chaque lancement). */
    setVersionChoice(group, gamePath) {
      if (!group) throw new Error('Jeu inconnu.');
      if (gamePath) d.versionChoice[group] = gamePath; else delete d.versionChoice[group];
      store.update({ versionChoice: d.versionChoice });
    },

    /** Note de 1 à 5 ; 0 pour l'effacer. */
    setRating(gamePath, rating) {
      const n = Math.round(Number(rating) || 0);
      if (n < 0 || n > 5) throw new Error('La note va de 1 à 5.');
      const o = (d.gameState[gamePath] ||= {});
      if (n) o.rating = n; else delete o.rating;
      if (!o.status && !o.rating && !o.notes) delete d.gameState[gamePath];
      persistState();
    },

    /** Crée une collection vide ; renvoie son nom. */
    createCollection(name) {
      const n = cleanName(name);
      if (!n) throw new Error('Donne un nom à la collection.');
      if (nameTaken(n)) throw new Error(`La collection « ${n} » existe déjà.`);
      d.collections[n] = [];
      persistCollections();
      return n;
    },

    renameCollection(oldName, name) {
      const n = cleanName(name);
      if (!d.collections[oldName]) throw new Error('Collection introuvable.');
      if (!n) throw new Error('Donne un nom à la collection.');
      if (nameTaken(n, oldName)) throw new Error(`La collection « ${n} » existe déjà.`);
      if (n !== oldName) {
        // garde l'ordre des collections
        d.collections = Object.fromEntries(Object.entries(d.collections).map(([k, v]) => [k === oldName ? n : k, v]));
      }
      persistCollections();
      return n;
    },

    deleteCollection(name) {
      delete d.collections[name];
      persistCollections();
    },

    /** Ajoute (ou retire) un jeu d'une collection. */
    setInCollection(gamePath, name, value = true) {
      const list = d.collections[name];
      if (!list) throw new Error('Collection introuvable.');
      const has = list.includes(gamePath);
      if (value && !has) list.push(gamePath);
      if (!value && has) list.splice(list.indexOf(gamePath), 1);
      persistCollections();
    },

    /** Ajoute ou retire des favoris ; renvoie le nouvel état. */
    toggleFavorite(gamePath, value = !d.favorites[gamePath]) {
      if (value) d.favorites[gamePath] = true; else delete d.favorites[gamePath];
      store.update({ favorites: d.favorites });
      return !!value;
    },

    /** Nom vide : on revient au nom d'origine. */
    setName(gamePath, name) {
      const n = String(name || '').trim();
      const o = entry(gamePath);
      if (n) o.name = n; else delete o.name;
      prune(gamePath);
      persist();
    },

    /** Copie l'image choisie dans le dossier du launcher et l'associe au jeu. */
    setCover(gamePath, imageFile) {
      const ext = path.extname(imageFile).toLowerCase();
      if (!IMAGE_EXT.has(ext)) throw new Error('Image non reconnue (png, jpg ou webp).');
      if (!fs.existsSync(imageFile)) throw new Error(`Image introuvable : ${imageFile}`);
      fs.mkdirSync(coversDir, { recursive: true });
      const id = crypto.createHash('sha1').update(gamePath.toLowerCase()).digest('hex').slice(0, 16);
      const dest = path.join(coversDir, `${id}-${Date.now()}${ext}`);
      fs.copyFileSync(imageFile, dest);
      const o = entry(gamePath);
      dropCoverFile(o);
      o.cover = pathToFileURL(dest).href;
      o.coverFile = dest;
      persist();
    },

    clearCover(gamePath) {
      const o = d.overrides[gamePath];
      if (!o) return;
      dropCoverFile(o);
      delete o.cover;
      delete o.coverFile;
      prune(gamePath);
      persist();
    },
  };
}

module.exports = { createGameMeta, STATUSES };

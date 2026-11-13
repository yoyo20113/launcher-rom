// Personnalisation d'un jeu : nom affiché et image, rangés dans config.overrides[chemin de la ROM].
// Le fichier de la ROM n'est jamais touché ; l'image choisie est copiée dans le dossier de données du launcher.
const fs = require('fs');
const path = require('path');
const crypto = require('crypto');
const { pathToFileURL } = require('url');

const IMAGE_EXT = new Set(['.png', '.jpg', '.jpeg', '.webp']);

function createGameMeta(store, coversDir) {
  const d = store.data;
  d.overrides ||= {};
  d.favorites ||= {};
  const persist = () => store.update({ overrides: d.overrides });
  const entry = (gamePath) => (d.overrides[gamePath] ||= {});
  const prune = (gamePath) => {
    const o = d.overrides[gamePath];
    if (o && !o.name && !o.cover) delete d.overrides[gamePath];
  };
  const dropCoverFile = (o) => {
    if (o?.coverFile) fs.rmSync(o.coverFile, { force: true });
  };

  return {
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

module.exports = { createGameMeta };

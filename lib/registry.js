// Registre d'émulateurs : possède `emulators`, `defaults` et `stats` de la config.
// Il décide (quel émulateur pour ce jeu, doublons, défauts) ; il ne lance rien.
const path = require('path');
const { byId } = require('./systems');
const { profileForExe } = require('./profiles');
const { newId } = require('./emulators');

const keyOf = (e) => `${(e.exe || '').toLowerCase()}|${e.args}`;
const profileOf = (emu) => profileForExe(emu.exe);
const under = (file, dir) => !!file && !!dir && file.toLowerCase().startsWith((dir.replace(/[\\/]+$/, '') + path.sep).toLowerCase());
const blank = () => ({ id: newId(), name: 'Nouvel émulateur', exe: '', args: '"{rom}"', systems: [] });

function createRegistry(store) {
  const d = store.data;
  d.emulators ||= [];
  d.defaults ||= {};
  d.stats ||= {};

  /**
   * Entrée « jumelle » installée par le launcher : même profil d'émulateur, et son exécutable est
   * dans le dossier d'une installation du catalogue (config.installed). RetroArch : même cœur (mêmes arguments).
   */
  const installedTwin = (emu) => {
    const profile = profileOf(emu);
    if (!profile) return null;
    const dirs = Object.values(d.installed || {}).map((i) => i.dir).filter(Boolean);
    return d.emulators.find((e) => e.id !== emu.id && dirs.some((dir) => under(e.exe, dir))
      && profileOf(e) === profile && (!profile.cores || e.args === emu.args)) || null;
  };

  /** Importe les réglages de `src` dans `target` (arguments personnalisés, consoles, défauts), puis retire `src`. */
  const mergeInto = (target, src) => {
    const profile = profileOf(src);
    const defaultArgs = profile?.args ?? '"{rom}"';
    if (src.args && src.args !== defaultArgs && !profile?.cores) target.args = src.args;
    target.systems = [...new Set([...target.systems, ...src.systems])];
    for (const [system, id] of Object.entries(d.defaults)) if (id === src.id) d.defaults[system] = target.id;
    d.emulators = d.emulators.filter((e) => e.id !== src.id);
  };

  const persist = (opts) => store.update({ emulators: d.emulators, defaults: d.defaults, stats: d.stats }, opts);

  return {
    /**
     * Ajoute les émulateurs qui ne sont pas déjà connus (même exécutable et mêmes arguments).
     * Un émulateur déjà installé par le launcher n'est pas ajouté en double : ses réglages sont importés
     * dans l'entrée installée. -> { added, merged: [{ from, into }] }
     */
    addDetected(list) {
      const known = new Set(d.emulators.map(keyOf));
      const added = [];
      const merged = [];
      for (const e of list) {
        if (known.has(keyOf(e))) continue;
        known.add(keyOf(e));
        d.emulators.push(e);
        const twin = installedTwin(e);
        if (twin) {
          mergeInto(twin, e);
          merged.push({ from: e.name, into: twin.name, intoId: twin.id, fromDir: path.dirname(e.exe) });
        } else added.push(e);
      }
      if (added.length || merged.length) persist();
      return { added, merged };
    },

    /**
     * Après le choix de l'exécutable d'une entrée ajoutée à la main : si c'est un émulateur déjà installé
     * par le launcher, importe ses réglages dans l'installé et supprime l'entrée manuelle.
     * -> { into: { id, name } } | null
     */
    importIfInstalled(id) {
      const emu = d.emulators.find((e) => e.id === id);
      const twin = emu && installedTwin(emu);
      if (!twin) return null;
      const fromDir = emu.exe ? path.dirname(emu.exe) : null;
      mergeInto(twin, emu);
      persist();
      return { into: { id: twin.id, name: twin.name }, fromDir };
    },

    /** Ajoute un émulateur vide à remplir à la main. */
    addBlank() {
      const emu = blank();
      d.emulators.push(emu);
      persist();
      return emu;
    },

    /** Modifie un émulateur. `defer` : écriture différée (saisie au clavier). */
    update(id, patch, opts) {
      const emu = d.emulators.find((e) => e.id === id);
      if (!emu) return false;
      for (const k of ['name', 'exe', 'args', 'systems']) if (k in patch) emu[k] = patch[k];
      persist(opts);
      return true;
    },

    remove(id) {
      d.emulators = d.emulators.filter((e) => e.id !== id);
      for (const [system, emuId] of Object.entries(d.defaults)) if (emuId === id) delete d.defaults[system];
      persist();
    },

    /** emulatorId vide : « demander à chaque fois ». */
    setDefault(system, emulatorId) {
      if (emulatorId) d.defaults[system] = emulatorId;
      else delete d.defaults[system];
      persist();
    },

    /**
     * Quel émulateur pour cette console ?
     * -> { emulator } | { choose: [{id, name}], systemName } | { error }
     */
    resolveForLaunch(system, emulatorId, remember) {
      const systemName = byId[system]?.name || system;
      const candidates = d.emulators.filter((e) => e.systems.includes(system));
      if (!candidates.length) return { error: `Aucun émulateur configuré pour ${systemName}. Ajoute-en un dans les réglages.` };
      let emulator = candidates.find((e) => e.id === emulatorId) || candidates.find((e) => e.id === d.defaults[system]);
      if (!emulator && candidates.length === 1) emulator = candidates[0];
      if (!emulator) return { choose: candidates.map(({ id, name }) => ({ id, name })), systemName };
      if (remember) {
        d.defaults[system] = emulator.id;
        persist();
      }
      return { emulator };
    },

    recordPlay(gamePath) {
      const s = d.stats[gamePath] || { plays: 0 };
      d.stats[gamePath] = { ...s, plays: s.plays + 1, last: Date.now() };
      persist();
    },

    /** Ajoute la durée d'une session au temps de jeu (ms). */
    addPlaytime(gamePath, ms) {
      const s = d.stats[gamePath];
      if (!s || !(ms > 0)) return;
      s.time = (s.time || 0) + ms;
      persist();
    },
  };
}

module.exports = { createRegistry };

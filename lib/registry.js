// Registre d'émulateurs : possède `emulators`, `defaults` et `stats` de la config.
// Il décide (quel émulateur pour ce jeu, doublons, défauts) ; il ne lance rien.
const { byId } = require('./systems');
const { newId } = require('./emulators');

const keyOf = (e) => `${(e.exe || '').toLowerCase()}|${e.args}`;
const blank = () => ({ id: newId(), name: 'Nouvel émulateur', exe: '', args: '"{rom}"', systems: [] });

function createRegistry(store) {
  const d = store.data;
  d.emulators ||= [];
  d.defaults ||= {};
  d.stats ||= {};

  const persist = (opts) => store.update({ emulators: d.emulators, defaults: d.defaults, stats: d.stats }, opts);

  return {
    /** Ajoute les émulateurs qui ne sont pas déjà connus (même exécutable et mêmes arguments). */
    addDetected(list) {
      const known = new Set(d.emulators.map(keyOf));
      const added = [];
      for (const e of list) {
        if (known.has(keyOf(e))) continue;
        known.add(keyOf(e));
        d.emulators.push(e);
        added.push(e);
      }
      if (added.length) persist();
      return added;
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
      d.stats[gamePath] = { plays: s.plays + 1, last: Date.now() };
      persist();
    },
  };
}

module.exports = { createRegistry };

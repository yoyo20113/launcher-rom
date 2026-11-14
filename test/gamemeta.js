// Statut, note et collections d'un jeu (sans Electron : config en mémoire).
const assert = require('assert');
const { createStore, memoryAdapter } = require('../lib/store');
const { createGameMeta } = require('../lib/gamemeta');

const adapter = memoryAdapter();
const store = createStore(adapter, {});
const meta = createGameMeta(store, 'covers-inutile');
const A = 'C:\roms\a.sfc';
const B = 'C:\roms\b.sfc';

// Statut et note
meta.setStatus(A, 'playing');
meta.setRating(A, 4);
assert.deepStrictEqual(adapter.saved.gameState[A], { status: 'playing', rating: 4 });
assert.throws(() => meta.setStatus(A, 'nimporte'), /Statut inconnu/);
assert.throws(() => meta.setRating(A, 9), /1 à 5/);
meta.setStatus(A, '');
meta.setRating(A, 0);
assert.strictEqual(adapter.saved.gameState[A], undefined, 'une fiche vide est supprimée');

// Collections
assert.strictEqual(meta.createCollection('  Coop  '), 'Coop');
assert.throws(() => meta.createCollection('coop'), /existe déjà/);
assert.throws(() => meta.createCollection('   '), /Donne un nom/);
meta.setInCollection(A, 'Coop', true);
meta.setInCollection(A, 'Coop', true); // pas de doublon
meta.setInCollection(B, 'Coop', true);
assert.deepStrictEqual(adapter.saved.collections.Coop, [A, B]);
meta.setInCollection(A, 'Coop', false);
assert.deepStrictEqual(adapter.saved.collections.Coop, [B]);
assert.throws(() => meta.setInCollection(A, 'Absente', true), /introuvable/);

meta.createCollection('À finir');
assert.strictEqual(meta.renameCollection('Coop', 'Multi'), 'Multi');
assert.deepStrictEqual(Object.keys(adapter.saved.collections), ['Multi', 'À finir'], "l'ordre est gardé");
assert.deepStrictEqual(adapter.saved.collections.Multi, [B]);
assert.throws(() => meta.renameCollection('Multi', 'à finir'), /existe déjà/);
meta.deleteCollection('Multi');
assert.deepStrictEqual(Object.keys(adapter.saved.collections), ['À finir']);

// Notes et version choisie
meta.setNotes(A, 'boss : feu');
assert.deepStrictEqual(adapter.saved.gameState[A], { notes: 'boss : feu' });
meta.setStatus(A, 'done');
meta.setNotes(A, '   ');
assert.deepStrictEqual(adapter.saved.gameState[A], { status: 'done' }, 'notes vides retirées, le reste gardé');
meta.setStatus(A, '');
assert.strictEqual(adapter.saved.gameState[A], undefined);
meta.setVersionChoice('snes|sonic', B);
assert.strictEqual(adapter.saved.versionChoice['snes|sonic'], B);
meta.setVersionChoice('snes|sonic', '');
assert.deepStrictEqual(adapter.saved.versionChoice, {});
assert.throws(() => meta.setVersionChoice('', B), /inconnu/);

console.log('gamemeta : OK');

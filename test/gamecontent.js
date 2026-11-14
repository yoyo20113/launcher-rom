// Test sans réseau : « Contenu pour ce jeu » (codes de triche libretro, manuel archive.org) avec un faux serveur.
const fs = require('fs');
const os = require('os');
const path = require('path');
const assert = require('assert');
const { createGameContent, parseCht, parseDatSerials, bestName, scoreManual, romSerial } = require('../lib/gamecontent');
const { createStore, memoryAdapter } = require('../lib/store');

const tmp = fs.mkdtempSync(path.join(os.tmpdir(), 'launcher-content-'));
const write = (name, buf) => { const p = path.join(tmp, name); fs.mkdirSync(path.dirname(p), { recursive: true }); fs.writeFileSync(p, buf); return p; };

(async () => {
  // --- Fichier .cht : rubriques (lignes sans code) et codes ---
  const cht = [
    'cheats = 4', '',
    'cheat0_desc = "Miscellaneous Codes"',
    'cheat1_desc = "Max Money"', 'cheat1_code = "94000130+FFFB0000+B2101D40+00000000"', 'cheat1_enable = false',
    'cheat2_desc = "Walk Through Walls"', 'cheat2_code = "1205DAA2+00000200"', 'cheat2_enable = false',
    'cheat3_desc = "Rubrique vide"',
  ].join('\r\n');
  const parsed = parseCht(cht);
  assert.equal(parsed.count, 2);
  assert.deepEqual(parsed.groups.map((g) => [g.title, g.cheats.length]), [['Miscellaneous Codes', 2]], 'une rubrique sans code est ignorée');
  assert.equal(parsed.groups[0].cheats[0].code, '94000130+FFFB0000+B2101D40+00000000');

  // --- Choix du fichier : hacks écartés, bonne région, noms abrégés / collés ---
  const names = [
    'Pokemon - Black Version (USA, Europe)',
    'Pokemon - Black Version (USA, Europe) (Pokemon - Blaze Black Version (v3.2) (Clean))',
    'Pokemon - Version Noire (France)',
    'Pokemon - Version Or HeartGold (France)',
    'Pokemon - HeartGold Version (USA)',
    'Pokemon - Leaf Green Version (V1.1)(USA)(Code Breaker)',
    'Pokemon (Unknown Version) (Unknown) (Code Breaker)',
  ];
  assert.equal(bestName(names, 'Pokemon - Black Version (USA, Europe)'), 'Pokemon - Black Version (USA, Europe)', 'pas le hack');
  assert.equal(bestName(names, 'Pokémon Or HeartGold - ROM Hélio'), 'Pokemon - Version Or HeartGold (France)', 'nom abrégé + signature');
  assert.equal(bestName(names, 'Pokemon - LeafGreen Version (USA)'), 'Pokemon - Leaf Green Version (V1.1)(USA)(Code Breaker)', '« leafgreen » = « leaf green »');
  assert.equal(bestName(names, 'Pokemon - FireRed Version (USA, Europe)'), null, '« Pokemon » seul ne suffit pas');

  // --- Code de jeu DS / GBA ---
  const nds = Buffer.alloc(0x200); nds.write('POKEMON B', 0, 'latin1'); nds.write('IRBF', 0x0c, 'latin1');
  const ndsFile = write('Pokémon Version Noire - ROM Hélio.nds', nds);
  assert.equal(romSerial(ndsFile, 'nds'), 'IRBF');
  assert.equal(romSerial(write('x.iso', nds), 'nds'), null);
  const dat = 'game (\n\tname "Pokemon - Version Noire (France)"\n\tregion "France"\n\tserial "IRBF"\n\trom ( name "x.nds" serial "IRBF" )\n)\n'
    + 'game (\n\tname "Pokemon - Black Version (USA, Europe)"\n\tregion "USA"\n\tserial "IRBO"\n)\n';
  assert.deepEqual(parseDatSerials(dat), { IRBF: ['Pokemon - Version Noire (France)'], IRBO: ['Pokemon - Black Version (USA, Europe)'] });

  // --- Score d'un manuel ---
  const words = ['pokemon', 'black'];
  const sm = (title, extra = {}) => scoreManual({ identifier: 'x', title, collection: ['manuals'], ...extra }, words, 'nds');
  assert.ok(sm('Pokémon Black manual (USA)') > sm('Nintendo Pokemon Black Version 2 45496742010 User\'s Manual'), 'le plus proche du titre');
  assert.equal(sm('Pokemon Black Player\'s Guide'), null, "un guide n'est pas un manuel");
  assert.equal(sm('Pokemon Black Game Boy Advance Manual'), null, "manuel d'une autre console");
  assert.equal(sm('Pokemon Red manual'), null, 'tous les mots du titre');

  // --- De bout en bout avec un faux serveur ---
  const calls = [];
  const reply = (body, ok = true) => ({ ok, status: ok ? 200 : 404, json: async () => body, text: async () => body, arrayBuffer: async () => Buffer.from(body) });
  const fetchImpl = async (url) => {
    calls.push(url);
    if (url.endsWith('/contents/cht')) return reply([{ name: 'Nintendo - Nintendo DS', sha: 'abc' }]);
    if (url.includes('/git/trees/abc')) return reply({ tree: names.map((n) => ({ type: 'blob', path: `${n}.cht` })) });
    if (url.includes('Version%20Noire%20(France).cht')) return reply(cht);
    if (url.includes('metadat/no-intro')) return reply(dat);
    if (url.includes('advancedsearch.php')) {
      const q = decodeURIComponent(url.match(/q=([^&]+)/)[1]);
      return reply({ response: { docs: /black/.test(q) ? [{ identifier: 'ds-pokemon-black', title: 'Pokémon Black manual (USA)', collection: ['manuals'] }] : [] } });
    }
    if (url.includes('/services/img/')) return reply('jpeg');
    if (url.includes('/metadata/ds-pokemon-black')) return reply({ files: [{ name: 'DS_Pokemon_Black_text.pdf', source: 'derivative' }, { name: 'DS_Pokemon_Black.pdf', source: 'original' }] });
    if (url.includes('/download/ds-pokemon-black/DS_Pokemon_Black.pdf')) return reply('%PDF-1.4');
    return reply('', false);
  };
  const store = createStore(memoryAdapter({}));
  const cacheDir = path.join(tmp, 'cache');
  const gc = createGameContent({ store, cacheDir, fetchImpl });
  const game = { system: 'nds', path: ndsFile, file: path.basename(ndsFile), name: 'Pokémon Version Noire' };

  const c = await gc.cheats(game);
  assert.equal(c.status, 'ok');
  assert.equal(c.name, 'Pokemon - Version Noire (France)', "nom exact d'après le code de jeu IRBF");
  assert.equal(c.count, 2);

  const m = await gc.manual(game);
  assert.equal(m.status, 'ok');
  assert.equal(m.id, 'ds-pokemon-black', 'manuel cherché avec le nom anglais (IRBO)');
  assert.ok(m.thumb.startsWith('file:'), 'vignette locale (CSP de la page)');

  const f = await gc.manualFile(game, m.id);
  assert.equal(fs.readFileSync(f.file, 'utf8'), '%PDF-1.4', 'le PDF original est téléchargé');

  // Tout est gardé : aucune nouvelle requête
  const before = calls.length;
  await gc.cheats(game); await gc.manual(game); await gc.manualFile(game, m.id);
  assert.equal(calls.length, before, 'cache disque');

  // Hors ligne : le cache suffit
  const offline = createGameContent({ store, cacheDir, fetchImpl: async () => { throw new Error('hors ligne'); } });
  assert.equal((await offline.cheats(game)).count, 2);

  // PDF posé à côté de la ROM : prioritaire
  write('Pokémon Version Noire - ROM Hélio.pdf', '%PDF-local');
  assert.equal((await gc.manual(game)).source, 'local');
  // PDF choisi à la main
  const chosen = write('autre/manuel.pdf', '%PDF-choisi');
  gc.setManual(game.path, chosen);
  const mm = await gc.manual(game);
  assert.equal(mm.file, chosen);
  assert.ok(mm.custom);
  gc.setManual(game.path, null);
  assert.equal(store.data.manuals[game.path], undefined);

  // Console sans base de triches
  assert.equal((await gc.cheats({ system: 'wiiu', path: 'x.wua', file: 'x.wua' })).status, 'unsupported');

  fs.rmSync(tmp, { recursive: true, force: true });
  console.log('✓ Contenu pour ce jeu : tout passe');
})().catch((e) => { console.error(e); process.exit(1); });

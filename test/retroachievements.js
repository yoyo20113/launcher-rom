// Test sans réseau : empreintes des ROMs + recherche du jeu + lecture des succès (faux serveur).
const fs = require('fs');
const os = require('os');
const path = require('path');
const crypto = require('crypto');
const assert = require('assert');
const { createRetroAchievements, hashRom, n64ToBigEndian } = require('../lib/retroachievements');
const { createStore, memoryAdapter } = require('../lib/store');

const md5 = (b) => crypto.createHash('md5').update(b).digest('hex');
const tmp = fs.mkdtempSync(path.join(os.tmpdir(), 'launcher-ra-'));
const write = (name, buf) => { const p = path.join(tmp, name); fs.writeFileSync(p, buf); return p; };

(async () => {
  // --- Empreintes ---
  const body = crypto.randomBytes(32768);
  const nes = write('a.nes', Buffer.concat([Buffer.from('NES\x1a', 'latin1'), Buffer.alloc(12), body]));
  assert.equal(hashRom(nes, 'nes'), md5(body), "NES : l'en-tête de 16 octets est ignoré");

  const snesBody = crypto.randomBytes(8192 * 4);
  assert.equal(hashRom(write('a.sfc', snesBody), 'snes'), md5(snesBody));
  assert.equal(hashRom(write('b.smc', Buffer.concat([Buffer.alloc(512), snesBody])), 'snes'), md5(snesBody), 'SNES : en-tête de 512 octets ignoré');

  const z64 = Buffer.concat([Buffer.from([0x80, 0x37, 0x12, 0x40]), crypto.randomBytes(1020)]);
  const v64 = Buffer.from(z64); for (let i = 0; i < v64.length; i += 2) { v64[i] = z64[i + 1]; v64[i + 1] = z64[i]; }
  const n64 = Buffer.from(z64); for (let i = 0; i < n64.length; i += 4) { n64[i] = z64[i + 3]; n64[i + 1] = z64[i + 2]; n64[i + 2] = z64[i + 1]; n64[i + 3] = z64[i]; }
  assert.ok(n64ToBigEndian(v64).equals(z64) && n64ToBigEndian(n64).equals(z64), 'N64 : v64 et n64 remis en z64');
  assert.equal(hashRom(write('c.v64', v64), 'n64'), md5(z64));

  const gba = crypto.randomBytes(2048);
  assert.equal(hashRom(write('d.gba', gba), 'gba'), md5(gba));
  assert.equal(hashRom(write('e.iso', gba), 'ps2'), null, 'disques : pas d\'empreinte');
  assert.equal(hashRom(write('f.zip', gba), 'gba'), null, 'archives : pas d\'empreinte');

  // --- Faux serveur RetroAchievements ---
  const calls = [];
  const gbaFile = write('Pokemon Emeraude (France).gba', gba);
  const server = async (url) => {
    calls.push(url);
    const u = new URL(url);
    const reply = (data, status = 200) => ({ ok: status === 200, status, json: async () => data });
    if (u.searchParams.get('y') !== 'bonne-cle') return reply({}, 401);
    if (u.pathname.endsWith('API_GetGameList.php')) {
      assert.equal(u.searchParams.get('i'), '5', 'console GBA');
      return reply([
        { ID: 1, Title: 'Autre jeu', Hashes: ['0'.repeat(32)] },
        { ID: 77, Title: 'Pokémon FireRed Version', Hashes: ['1'.repeat(32)] },
        { ID: 515, Title: 'Pokemon Emeraude', Hashes: [md5(gba).toUpperCase()] },
      ]);
    }
    if (u.pathname.endsWith('API_GetGameInfoAndUserProgress.php')) {
      if (u.searchParams.get('g') === '77') return reply({ ID: 77, Title: 'Pokémon FireRed Version', Achievements: {} });
      assert.equal(u.searchParams.get('g'), '515');
      return reply({
        ID: 515, Title: 'Pokemon Emeraude', ImageIcon: '/Images/000001.png',
        Achievements: {
          2: { ID: 2, Title: 'Second', Description: 'd2', Points: 10, BadgeName: '222', DisplayOrder: 2 },
          1: { ID: 1, Title: 'Premier', Description: 'd1', Points: 5, BadgeName: '111', DisplayOrder: 1, DateEarned: '2026-11-01 10:00:00' },
        },
      });
    }
    if (u.pathname.endsWith('API_GetUserProfile.php')) return reply({ User: 'moi', TotalPoints: 42 });
    return reply({}, 404);
  };

  const store = createStore(memoryAdapter(), {});
  const ra = createRetroAchievements({ store, cacheDir: path.join(tmp, 'cache'), fetchImpl: server });
  const game = { path: gbaFile, file: path.basename(gbaFile), name: 'Pokemon Emeraude', system: 'gba' };

  assert.equal((await ra.forGame(game)).status, 'nocreds');
  assert.deepEqual(await ra.test('moi', 'mauvaise'), { ok: false, error: 'Pseudo ou clé API refusés par RetroAchievements.' });
  assert.equal((await ra.test('moi', 'bonne-cle')).ok, true);

  store.update({ retroAchievements: { user: 'moi', key: 'bonne-cle' } });
  assert.equal((await ra.forGame({ ...game, system: 'switch' })).status, 'unsupported');

  const r = await ra.forGame(game);
  assert.equal(r.status, 'ok');
  assert.equal(r.by, 'hash', 'retrouvé par empreinte');
  assert.equal(r.total, 2);
  assert.equal(r.earned, 1);
  assert.equal(r.earnedPoints, 5);
  assert.equal(r.points, 15);
  assert.deepEqual(r.achievements.map((a) => a.title), ['Premier', 'Second'], 'ordre du site');
  assert.ok(r.achievements[0].badge.endsWith('/Badge/111.png'));
  assert.ok(r.achievements[1].badge.endsWith('/Badge/222_lock.png'), 'succès verrouillé = image grisée');

  // La liste de la console est lue sur disque la seconde fois, la progression gardée en mémoire
  const before = calls.length;
  await ra.forGame(game);
  assert.equal(calls.length, before, 'aucun nouvel appel réseau');

  // Retrouvé par le titre quand l'empreinte ne correspond pas (autre version de la ROM)
  const other = write('Pokemon Emeraude (Europe).gba', crypto.randomBytes(2048));
  const byTitle = await ra.forGame({ ...game, path: other, file: path.basename(other) });
  assert.equal(byTitle.by, 'title');

  // Nom français d'une ROM modifiée : retrouvé par le titre anglais
  const fr = await ra.forGame({ ...game, path: write('Pokémon Rouge Feu - ROM Hélio.gba', crypto.randomBytes(64)), file: 'Pokémon Rouge Feu - ROM Hélio.gba', name: 'Pokémon Rouge Feu' });
  assert.equal(fr.by, 'title');
  assert.equal(fr.id, 77);

  const none = await ra.forGame({ ...game, path: write('Inconnu.gba', crypto.randomBytes(64)), file: 'Inconnu.gba', name: 'Inconnu' });
  assert.equal(none.status, 'nogame');

  // Clé refusée -> erreur lisible, pas d'exception
  store.update({ retroAchievements: { user: 'moi', key: 'fausse' } });
  fs.rmSync(path.join(tmp, 'cache'), { recursive: true, force: true });
  const bad = await ra.forGame(game);
  assert.equal(bad.status, 'error');
  assert.match(bad.error, /refusés/);

  fs.rmSync(tmp, { recursive: true, force: true });
  console.log('retroachievements OK');
})().catch((e) => { console.error(e); process.exit(1); });

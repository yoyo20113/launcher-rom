// Emplacements d'un émulateur : dossier de données portable ou standard (lib/locations.js).
// Lancer avec : node test/locations.js
const fs = require('fs');
const os = require('os');
const path = require('path');
const assert = require('assert');
const { createLocations } = require('../lib/locations');
const { PROFILES } = require('../lib/profiles');

const tmp = fs.mkdtempSync(path.join(os.tmpdir(), 'launcher-loc-'));
const home = path.join(tmp, 'home');
const sys = { appdata: path.join(home, 'Roaming'), localappdata: path.join(home, 'Local'), documents: path.join(home, 'Documents') };
const { dataDir } = createLocations(sys);
const touch = (p) => { fs.mkdirSync(path.dirname(p), { recursive: true }); fs.writeFileSync(p, ''); };
const mkdir = (p) => fs.mkdirSync(p, { recursive: true });
const emu = (rel) => { const exe = path.join(tmp, 'emus', rel); touch(exe); return { exe }; };

try {
  // Chaque profil a un id unique
  const ids = PROFILES.map((p) => p.id);
  assert.ok(ids.every(Boolean), 'tous les profils ont un id');
  assert.equal(new Set(ids).size, ids.length, 'ids uniques');

  // Émulateur sans emplacements connus
  assert.equal(dataDir(emu('mgba/mGBA.exe')), null);
  assert.equal(dataDir({ exe: path.join(tmp, 'inconnu.exe') }), null);

  // Dolphin : portable.txt -> User ; sinon AppData, puis Documents ; jamais lancé -> AppData
  const dolphin = emu('dolphin/Dolphin.exe');
  assert.deepEqual(dataDir(dolphin), { dir: path.join(sys.appdata, 'Dolphin Emulator'), portable: false, exists: false });
  mkdir(path.join(sys.documents, 'Dolphin Emulator'));
  assert.equal(dataDir(dolphin).dir, path.join(sys.documents, 'Dolphin Emulator'), 'le dossier standard qui existe');
  mkdir(path.join(sys.appdata, 'Dolphin Emulator'));
  assert.equal(dataDir(dolphin).dir, path.join(sys.appdata, 'Dolphin Emulator'), 'AppData avant Documents');
  touch(path.join(path.dirname(dolphin.exe), 'portable.txt'));
  assert.deepEqual(dataDir(dolphin), { dir: path.join(path.dirname(dolphin.exe), 'User'), portable: true, exists: false });

  // PCSX2 : l'un ou l'autre marqueur suffit
  const pcsx2 = emu('pcsx2/pcsx2-qt.exe');
  assert.equal(dataDir(pcsx2).portable, false);
  touch(path.join(path.dirname(pcsx2.exe), 'portable.txt'));
  assert.equal(dataDir(pcsx2).dir, path.dirname(pcsx2.exe));

  // PPSSPP : portable sauf installed.txt
  const ppsspp = emu('ppsspp/PPSSPPWindows64.exe');
  assert.equal(dataDir(ppsspp).dir, path.join(path.dirname(ppsspp.exe), 'memstick'));
  touch(path.join(path.dirname(ppsspp.exe), 'installed.txt'));
  assert.equal(dataDir(ppsspp).dir, path.join(sys.documents, 'PPSSPP'));

  // Cemu : dossier portable (Cemu 2), réglages à côté de l'exécutable (Cemu 1), sinon AppData
  const cemu = emu('cemu/Cemu.exe');
  assert.equal(dataDir(cemu).dir, path.join(sys.appdata, 'Cemu'));
  touch(path.join(path.dirname(cemu.exe), 'settings.xml'));
  assert.equal(dataDir(cemu).dir, path.dirname(cemu.exe), 'Cemu 1');
  mkdir(path.join(path.dirname(cemu.exe), 'portable'));
  assert.equal(dataDir(cemu).dir, path.join(path.dirname(cemu.exe), 'portable'), 'Cemu 2');

  // Forks de Yuzu : chacun sous son nom
  assert.equal(dataDir(emu('eden/eden.exe')).dir, path.join(sys.appdata, 'eden'));
  assert.equal(dataDir(emu('citron/citron.exe')).dir, path.join(sys.appdata, 'citron'));

  // Azahar : le premier des dossiers Azahar / Citra / Lime3DS qui existe
  const citra = emu('citra/citra-qt.exe');
  assert.equal(dataDir(citra).dir, path.join(sys.appdata, 'Azahar'));
  mkdir(path.join(sys.appdata, 'Lime3DS'));
  assert.equal(dataDir(citra).dir, path.join(sys.appdata, 'Lime3DS'));

  // Flycast et melonDS, jamais lancés : à côté de leur exécutable
  const flycast = emu('flycast/flycast.exe');
  assert.deepEqual(dataDir(flycast), { dir: path.dirname(flycast.exe), portable: false, exists: true });
  mkdir(path.join(sys.appdata, 'flycast'));
  assert.equal(dataDir(flycast).dir, path.join(sys.appdata, 'flycast'), 'déjà lancé avec ses données dans AppData');
  assert.equal(dataDir(emu('melon/melonDS.exe')).dir, path.join(tmp, 'emus', 'melon'));

  // Rien n'est jamais créé par la lecture des emplacements
  assert.equal(fs.existsSync(path.join(sys.appdata, 'eden')), false);

  console.log('OK locations');
} finally {
  fs.rmSync(tmp, { recursive: true, force: true });
}

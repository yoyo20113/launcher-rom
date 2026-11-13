// Base de jaquettes : nom de ROM -> jaquette, sur une petite base de test (sans téléchargement).
const assert = require('assert');
const fs = require('fs');
const os = require('os');
const path = require('path');
const { createCoverDb, titleKey, switchTitleId } = require('../lib/coverdb');
const { scanLibrary } = require('../lib/scanner');

const tmp = fs.mkdtempSync(path.join(os.tmpdir(), 'coverdb-'));
const db = path.join(tmp, 'jaquettes');
const write = (system, files, ids = {}) => {
  fs.mkdirSync(path.join(db, system), { recursive: true });
  const keys = {};
  for (const f of files) {
    fs.writeFileSync(path.join(db, system, f), 'jpg');
    keys[titleKey(f.replace(/\.jpg$/, ''))] = f;
  }
  for (const f of Object.values(ids)) fs.writeFileSync(path.join(db, system, f), 'jpg');
  fs.writeFileSync(path.join(db, system, 'index.json'), JSON.stringify({ keys, ids }));
};

// Clés de titre
assert.equal(titleKey('Legend of Zelda, The - A Link to the Past (USA) (Rev 1)'), 'legend of zelda link to past');
assert.equal(titleKey('The Legend of Zelda: A Link to the Past'), 'legend of zelda link to past');
assert.equal(titleKey('Ratchet & Clank [!]'), titleKey('Ratchet _ Clank (Europe)'));
assert.equal(titleKey('Final Fantasy VII (France) (Disc 1)'), 'final fantasy 7');
assert.equal(titleKey('Mega Man X'), 'mega man x', '« X » reste une lettre');
assert.equal(titleKey('Pokémon™ Épée'), 'pokemon epee');
assert.equal(switchTitleId('Super Mario Odyssey [0100000000010000][v0].nsp'), '0100000000010000');
assert.equal(switchTitleId('Super Mario Odyssey [0100000000010800][v65536]'), '0100000000010000', 'mise à jour -> jeu de base');
assert.equal(switchTitleId('Super Mario Odyssey'), null);

write('snes', ['Legend of Zelda, The - A Link to the Past (Europe).jpg', 'Super Mario World (Europe).jpg', 'Super Mario Kart (Europe).jpg', 'Final Fantasy III (USA).jpg']);
write('gb', ['Pokemon - Red Version (USA, Europe).jpg', 'Pokemon - Blue Version (USA, Europe).jpg']);
write('switch', ['Super Mario Odyssey [0100000000010000].jpg'], { '0100000000010000': 'Super Mario Odyssey [0100000000010000].jpg', '01007EF00011E000': 'zelda.jpg' });
write('arcade', ["Street Fighter II'_ Champion Edition (World 920313).jpg"], { sf2ce: "Street Fighter II'_ Champion Edition (World 920313).jpg" });

// Noms de ROMs téléchargées (signature, version, DLC, format) et sigles
write('gba', ['Pokemon - Version Emeraude (France).jpg', 'Pokemon - Version Rouge Feu (France).jpg']);
write('wiiu', ['Legend of Zelda, The - Breath of the Wild (Europe).jpg']);
write('ps1', ['Castlevania - Symphony of the Night (USA).jpg']);
fs.writeFileSync(path.join(db, 'switch', 'index.json'), JSON.stringify({
  keys: {
    // rangées du plus diffusé au moins diffusé
    [titleKey('Super Smash Bros. Ultimate')]: 'Super Smash Bros. Ultimate [01006A800016E000].jpg',
    [titleKey('Cadence of Hyrule: Crypt of the NecroDancer Featuring The Legend of Zelda')]: 'Cadence of Hyrule_ Crypt of the NecroDancer Featuring The Legend of Zelda [01000B900D8B0000].jpg',
    [titleKey('Super Mario Odyssey')]: 'Super Mario Odyssey [0100000000010000].jpg',
    [titleKey('Super Sports Blast Unlimited')]: 'Super Sports Blast Unlimited [0100AAAA00000000].jpg',
  },
  ids: { '0100000000010000': 'Super Mario Odyssey [0100000000010000].jpg', '01007EF00011E000': 'zelda.jpg' },
}));
for (const f of ['Super Smash Bros. Ultimate [01006A800016E000].jpg', 'Cadence of Hyrule_ Crypt of the NecroDancer Featuring The Legend of Zelda [01000B900D8B0000].jpg', 'Super Sports Blast Unlimited [0100AAAA00000000].jpg']) {
  fs.writeFileSync(path.join(db, 'switch', f), 'jpg');
}

const covers = createCoverDb(db);
const hit = (system, base) => path.basename(covers.find(system, base) || '(rien)');

assert.equal(hit('snes', 'Super Mario World (USA)'), 'Super Mario World (Europe).jpg', 'autre région');
assert.equal(hit('snes', 'super_mario_world'), 'Super Mario World (Europe).jpg', 'souligné');
assert.equal(hit('snes', 'The Legend of Zelda - A Link to the Past'), 'Legend of Zelda, The - A Link to the Past (Europe).jpg', 'article déplacé');
assert.equal(hit('snes', 'Legend of Zelda - A Link to the Past, The (Fr)'), 'Legend of Zelda, The - A Link to the Past (Europe).jpg');
assert.equal(hit('snes', 'Final Fantasy 3'), 'Final Fantasy III (USA).jpg', 'chiffres romains');
assert.equal(hit('snes', 'Super Mario Wrld'), 'Super Mario World (Europe).jpg', 'faute de frappe');
assert.equal(hit('snes', 'zelda a link to the past'), 'Legend of Zelda, The - A Link to the Past (Europe).jpg', 'nom abrégé');
assert.equal(hit('gb', 'Pokemon Red'), 'Pokemon - Red Version (USA, Europe).jpg', 'nom abrégé');
assert.equal(hit('gb', 'Pokemon'), '(rien)', 'un seul mot : trop ambigu');
assert.equal(hit('snes', 'Donkey Kong Country'), '(rien)', 'jeu absent de la base');
assert.equal(hit('switch', 'Mario [0100000000010000][v0]'), 'Super Mario Odyssey [0100000000010000].jpg', 'id de titre');
assert.equal(hit('switch', 'BOTW [01007EF00011E800][v786432]'), 'zelda.jpg', 'id de mise à jour');
assert.equal(hit('switch', 'Super Mario Odyssey'), 'Super Mario Odyssey [0100000000010000].jpg', 'nom sans id');
assert.equal(hit('arcade', 'sf2ce'), "Street Fighter II'_ Champion Edition (World 920313).jpg", 'nom court arcade');
assert.equal(hit('n64', 'Super Mario 64'), '(rien)', 'console sans base');
assert.equal(hit('gba', 'Pokemon Émeraude - ROM Hélio'), 'Pokemon - Version Emeraude (France).jpg', 'signature + ordre des mots');
assert.equal(hit('gba', 'Pokémon Rouge Feu - ROM Hélio'), 'Pokemon - Version Rouge Feu (France).jpg');
assert.equal(hit('switch', 'SSBU v13.0.2 Incl all Dlcs Eur - Nufan'), 'Super Smash Bros. Ultimate [01006A800016E000].jpg', 'sigle, le plus diffusé');
assert.equal(hit('switch', 'Cadence of Hyrule V1.5.0 Incl. 4 Dlcs Eur SuperXCi - CLC'), 'Cadence of Hyrule_ Crypt of the NecroDancer Featuring The Legend of Zelda [01000B900D8B0000].jpg', 'début de titre');
assert.equal(hit('switch', 'Truc Machin v1.0.0 Eur - CLC'), '(rien)', 'jeu inconnu malgré le nettoyage');
assert.equal(hit('ps1', 'Castlevania - Symphony of the Night (USA)'), 'Castlevania - Symphony of the Night (USA).jpg', 'un vrai sous-titre n’est pas coupé');

// Scanner : jaquette locale d'abord, base ensuite
const roms = path.join(tmp, 'roms');
fs.mkdirSync(path.join(roms, 'covers'), { recursive: true });
fs.writeFileSync(path.join(roms, 'Super Mario World (USA).sfc'), '');
fs.writeFileSync(path.join(roms, 'Super Mario Kart (USA).sfc'), '');
fs.writeFileSync(path.join(roms, 'covers', 'Super Mario Kart (USA).png'), '');
const { games } = scanLibrary([{ path: roms, system: 'auto' }], { coverDb: covers });
const cover = (name) => decodeURIComponent(games.find((g) => g.name === name).cover || '');
assert.ok(cover('Super Mario World').endsWith('/jaquettes/snes/Super Mario World (Europe).jpg'), 'jaquette de la base');
assert.ok(cover('Super Mario Kart').endsWith('/covers/Super Mario Kart (USA).png'), 'la jaquette locale passe avant');
// Jeu Wii U décompressé : titre et jaquette d'après meta/meta.xml, pas « U-King »
const wiiu = path.join(tmp, 'wiiu-roms', 'wiiu', 'BOTW_EUR');
fs.mkdirSync(path.join(wiiu, 'code'), { recursive: true });
fs.mkdirSync(path.join(wiiu, 'meta'));
fs.writeFileSync(path.join(wiiu, 'code', 'U-King.rpx'), '');
fs.writeFileSync(path.join(wiiu, 'meta', 'meta.xml'), '<menu><longname_en type="string">The Legend of Zelda\nBreath of the Wild</longname_en></menu>');
const botw = scanLibrary([{ path: path.join(tmp, 'wiiu-roms'), system: 'auto' }], { coverDb: covers }).games[0];
assert.equal(botw.name, 'The Legend of Zelda Breath of the Wild');
assert.ok(decodeURIComponent(botw.cover).endsWith('/Legend of Zelda, The - Breath of the Wild (Europe).jpg'), 'jaquette Wii U');

const none = scanLibrary([{ path: roms, system: 'auto' }], { coverDb: null }).games;
assert.equal(none.find((g) => g.name === 'Super Mario World').cover, undefined, 'sans base');

fs.rmSync(tmp, { recursive: true, force: true });
console.log('coverdb OK');

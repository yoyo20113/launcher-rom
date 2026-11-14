// Identification des jeux : contenu des ROMs (en-têtes, CRC), listes officielles, noms de fichiers piégeux.
// Tout est fabriqué ici (fausses ROMs, fausses listes No-Intro / Redump) : aucun téléchargement.
const assert = require('assert');
const fs = require('fs');
const os = require('os');
const path = require('path');
const { readRomInfo, sniffSystem, crc32 } = require('../lib/romid');
const { createGameDb, parseDat, normSerial } = require('../lib/gamedb');
const { createIdentifier } = require('../lib/identify');
const { createTitleIndex, titleKey } = require('../lib/titlematch');
const { scanLibrary } = require('../lib/scanner');
const { writeZip } = require('../lib/saves');
const { createStore, memoryAdapter } = require('../lib/store');

const tmp = fs.mkdtempSync(path.join(os.tmpdir(), 'identify-'));
const put = (rel, buf) => {
  const f = path.join(tmp, rel);
  fs.mkdirSync(path.dirname(f), { recursive: true });
  fs.writeFileSync(f, buf);
  return f;
};
const hex = (n) => n.toString(16).toUpperCase().padStart(8, '0');
const crcOf = (buf) => hex(crc32(buf));
const filled = (size, seed) => { const b = Buffer.alloc(size); for (let i = 0; i < size; i++) b[i] = (i * 31 + seed * 7) & 0xff; return b; };

// ---------- fabrication de ROMs ----------
/** Petite image ISO 9660 : files = { 'SYSTEM.CNF': Buffer, PSP_GAME: { 'PARAM.SFO': Buffer } }. */
function iso9660(files) {
  const sectors = new Map();
  let next = 18;
  const record = (name, extent, size, dir) => {
    const n = Buffer.from(name, 'latin1');
    const len = 33 + n.length + (n.length % 2 === 0 ? 1 : 0);
    const r = Buffer.alloc(len);
    r[0] = len; r.writeUInt32LE(extent, 2); r.writeUInt32BE(extent, 6); r.writeUInt32LE(size, 10); r.writeUInt32BE(size, 14);
    r[25] = dir ? 2 : 0; r[32] = n.length; n.copy(r, 33);
    return r;
  };
  const writeDir = (tree) => {
    const at = next++;
    const recs = [record('\0', at, 2048, true), record('\x01', at, 2048, true)];
    for (const [name, v] of Object.entries(tree)) {
      if (Buffer.isBuffer(v)) {
        const ext = next; next += Math.ceil(v.length / 2048) || 1;
        for (let i = 0; i * 2048 < v.length; i++) sectors.set(ext + i, v.subarray(i * 2048, (i + 1) * 2048));
        recs.push(record(`${name};1`, ext, v.length, false));
      } else {
        const sub = writeDir(v);
        recs.push(record(name, sub, 2048, true));
      }
    }
    sectors.set(at, Buffer.concat(recs));
    return at;
  };
  const root = writeDir(files);
  const pvd = Buffer.alloc(2048);
  pvd[0] = 1; pvd.write('CD001', 1, 'latin1'); pvd[6] = 1;
  record('\0', root, 2048, true).copy(pvd, 156);
  sectors.set(16, pvd);
  const out = Buffer.alloc(next * 2048);
  for (const [lba, b] of sectors) b.copy(out, lba * 2048);
  return out;
}
/** Même image en secteurs bruts de CD (2352 octets, mode 2). */
function rawCd(isoBuf) {
  const n = isoBuf.length / 2048;
  const out = Buffer.alloc(n * 2352);
  const sync = Buffer.from([0, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 0]);
  for (let i = 0; i < n; i++) {
    sync.copy(out, i * 2352);
    out[i * 2352 + 15] = 2;
    isoBuf.copy(out, i * 2352 + 24, i * 2048, (i + 1) * 2048);
  }
  return out;
}
/** PARAM.SFO minimal. */
function sfo(fields) {
  const keys = Object.keys(fields);
  const keyTable = Buffer.from(keys.map((k) => `${k}\0`).join(''), 'latin1');
  const datas = keys.map((k) => { const b = Buffer.alloc(Math.ceil((Buffer.byteLength(fields[k]) + 1) / 4) * 4); b.write(fields[k]); return b; });
  const keyStart = 20 + keys.length * 16;
  const dataStart = keyStart + keyTable.length + ((4 - (keyTable.length % 4)) % 4);
  const head = Buffer.alloc(dataStart);
  head.writeUInt32BE(0x00505346, 0); head.writeUInt32LE(0x101, 4); head.writeUInt32LE(keyStart, 8); head.writeUInt32LE(dataStart, 12); head.writeUInt32LE(keys.length, 16);
  let kOff = 0; let dOff = 0;
  keys.forEach((k, i) => {
    const e = 20 + i * 16;
    head.writeUInt16LE(kOff, e); head.writeUInt16LE(0x0204, e + 2); head.writeUInt32LE(Buffer.byteLength(fields[k]) + 1, e + 4);
    head.writeUInt32LE(datas[i].length, e + 8); head.writeUInt32LE(dOff, e + 12);
    kOff += k.length + 1; dOff += datas[i].length;
  });
  keyTable.copy(head, keyStart);
  return Buffer.concat([head, ...datas]);
}
const gcDisc = (id, title, wii = false) => {
  const h = Buffer.alloc(0x440);
  h.write(id, 0, 'latin1');
  if (wii) h.writeUInt32BE(0x5d1c9ea3, 0x18); else h.writeUInt32BE(0xc2339f3d, 0x1c);
  h.write(title, 0x20, 'latin1');
  return h;
};

// ---------- les ROMs ----------
const gba = filled(0x4000, 1); gba.write('POKEMON EMER', 0xa0, 'latin1'); gba.write('BPEF', 0xac, 'latin1');
const gbaHack = filled(0x4000, 2); gbaHack.write('BPEF', 0xac, 'latin1'); // code du jeu gardé, contenu modifié
const nesBody = filled(0x8000, 3);
const nes = Buffer.concat([Buffer.from('NES\x1a\x02\x01\0\0\0\0\0\0\0\0\0\0', 'latin1'), nesBody]);
const snesBody = filled(0x8000, 4);
const snes = Buffer.concat([Buffer.alloc(512), snesBody]); // en-tête de copieur de 512 octets
const n64 = filled(0x1000, 5); n64.writeUInt32BE(0x80371240, 0); n64.write('SUPER MARIO 64', 0x20, 'latin1'); n64.write('NSME', 0x3b, 'latin1');
const v64 = Buffer.from(n64); for (let i = 0; i < v64.length; i += 2) { v64[i] = n64[i + 1]; v64[i + 1] = n64[i]; }
const zipped = filled(0x2000, 6);
const nds = Buffer.alloc(0x1000); nds.write('POKEMON B', 0, 'latin1'); nds.write('IRBF', 0x0c, 'latin1'); nds.writeUInt32LE(0x200, 0x68);
nds.write('Pokémon Version Noire\nNintendo', 0x200 + 0x440, 'utf16le');
const n3ds = Buffer.alloc(0x4400); n3ds.write('NCSD', 0x100, 'latin1'); n3ds.writeUInt32LE(0x20, 0x120); // NCCH à 0x20 * 0x200
n3ds.write('NCCH', 0x4000 + 0x100, 'latin1'); n3ds.write('CTR-P-AXCE', 0x4000 + 0x150, 'latin1');
const ps1Iso = iso9660({ 'SYSTEM.CNF': Buffer.from('BOOT = cdrom:\\SCUS_941.63;1\r\nTCB = 4\r\n') });
const ps2Iso = iso9660({ 'SYSTEM.CNF': Buffer.from('BOOT2 = cdrom0:\\SLUS_203.12;1\r\nVER = 1.00\r\n') });
const pspIso = iso9660({ 'UMD_DATA.BIN': Buffer.from('ULUS-10041|0000000000000001|0001|G'), PSP_GAME: { 'PARAM.SFO': sfo({ DISC_ID: 'ULUS10041', TITLE: 'GTA: Liberty City Stories' }) } });
const chd = Buffer.alloc(124); chd.write('MComprHD', 0, 'latin1'); chd.writeUInt32BE(124, 8); chd.writeUInt32BE(5, 12);
Buffer.from('AB'.repeat(20), 'hex').copy(chd, 64);
const pfs = (() => {
  const names = Buffer.from('0100000000010000000000000000000a.tik\0abcdef.nca\0', 'latin1');
  const h = Buffer.alloc(16 + 2 * 24); h.write('PFS0', 0, 'latin1'); h.writeUInt32LE(2, 4); h.writeUInt32LE(names.length, 8);
  h.writeUInt32LE(0, 16 + 16); h.writeUInt32LE(37, 16 + 24 + 16);
  return Buffer.concat([h, names, Buffer.alloc(64)]);
})();
const ipbin = Buffer.alloc(2352); ipbin.write('SEGA SEGAKATANA SEGA ENTERPRISES', 16, 'latin1'); ipbin.write('MK-51000  ', 16 + 0x40, 'latin1'); ipbin.write('SONIC ADVENTURE', 16 + 0x80, 'latin1');

const R = 'ROMs';
const files = {
  gba: put(`${R}/GBA/pkmn_emer_fr_final.gba`, gba),
  gbaHack: put(`${R}/GBA/Pokemon Emeraude (Hack Turbo).gba`, gbaHack),
  nes: put(`${R}/NES/smb.nes`, nes),
  snes: put(`${R}/SNES/sfc_game_01.smc`, snes),
  v64: put(`${R}/N64/mario64.v64`, v64),
  zip: put(`${R}/GB/archive.zip`, Buffer.alloc(0)),
  nds: put(`${R}/NDS/nds_0042.nds`, nds),
  n3ds: put(`${R}/3DS/smash.3ds`, n3ds),
  gc: put(`${R}/GameCube/disque 1.iso`, gcDisc('GALE01', 'Super Smash Bros Melee')),
  wbfs: put(`${R}/Wii/mkw.wbfs`, Buffer.concat([Buffer.from('WBFS'), Buffer.alloc(0x200 - 4), gcDisc('RMCP01', 'MARIO KART Wii', true)])),
  rvz: put(`${R}/Wii/mkw2.rvz`, Buffer.concat([Buffer.from('RVZ\x01'), Buffer.alloc(0x58 - 4), gcDisc('RMCP01', 'MARIO KART Wii', true)])),
  ps1: put(`${R}/PS1/FF7/disc1.bin`, rawCd(ps1Iso)),
  cue: put(`${R}/PS1/FF7/disc1.cue`, Buffer.from('FILE "disc1.bin" BINARY\r\n  TRACK 01 MODE2/2352\r\n    INDEX 01 00:00:00\r\n')),
  ps2: put(`${R}/Divers/mystere.iso`, ps2Iso), // hors d'un dossier de console : reconnu par son contenu
  psp: put(`${R}/PSP/gta.iso`, pspIso),
  chd: put(`${R}/PS2/ffx.chd`, chd),
  nsp: put(`${R}/Switch/odyssey_final.nsp`, pfs),
  gdi: put(`${R}/Dreamcast/SA/disc.gdi`, Buffer.from('3\r\n1 0 4 2352 track01.bin 0\r\n2 600 0 2352 track02.raw 0\r\n3 45000 4 2352 track03.bin 0\r\n')),
  sf2: put(`${R}/Arcade/sf2ce.zip`, Buffer.alloc(22)),
  smwEu: put(`${R}/SNES/smw_eu.sfc`, filled(0x1000, 12)),
  dkc2: put(`${R}/SNES/Donkey Kong Country 2 (Fr).sfc`, filled(0x1000, 9)),
  smb3: put(`${R}/SNES/Super Mario Bros 3.sfc`, filled(0x1000, 10)),
  unknown: put(`${R}/SNES/Mon Super Homebrew.sfc`, filled(0x1000, 11)),
};
put(`${R}/Dreamcast/SA/track01.bin`, Buffer.alloc(2352));
put(`${R}/Dreamcast/SA/track03.bin`, ipbin);
const inner = put('zipsrc/Tetris (World) (Rev 1).gb', zipped);
writeZip(files.zip, [{ name: 'Tetris (World) (Rev 1).gb', abs: inner }, { name: 'lisezmoi.txt', abs: put('zipsrc/l.txt', Buffer.from('salut')) }]);
fs.rmSync(files.sf2); writeZip(files.sf2, [{ name: 'sf2.bin', abs: inner }]);

// ---------- fausses listes officielles ----------
const game = (name, rom = '', serial = '') => `game (\n\tname "${name}"\n${serial ? `\tserial "${serial}"\n` : ''}\trom ( name "${name}.bin" size 1 ${rom} ${serial ? `serial "${serial}" ` : ''})\n)\n`;
const DATS = {
  'Nintendo - Game Boy Advance': game('Pokemon - Version Emeraude (France)', `crc ${crcOf(gba)}`, 'BPEF') + game('Pokemon - Emerald Version (USA, Europe)', 'crc 12345678', 'BPEE'),
  'Nintendo - Nintendo Entertainment System': game('Super Mario Bros. (World)', `crc ${crcOf(nesBody)}`),
  'Nintendo - Super Nintendo Entertainment System': game('Super Mario World (USA)', `crc ${crcOf(snesBody)}`)
    + game('Super Mario World (Europe) (Rev 1)', `crc ${crcOf(filled(0x1000, 12))}`)
    + game('Donkey Kong Country (Europe) (En,Fr,De)', 'crc 11111111') + game("Donkey Kong Country 2 - Diddy's Kong Quest (Europe) (En,Fr,De)", 'crc 22222222')
    + game('Super Mario Bros. (World) (NES Conversion)', 'crc 33333333') + game('Super Mario All-Stars (Europe)', 'crc 44444444'),
  'Nintendo - Nintendo 64': game('Super Mario 64 (USA)', `crc ${crcOf(n64)}`, 'NSME'),
  'Nintendo - Game Boy': game('Tetris (World) (Rev 1)', `crc ${crcOf(zipped)}`),
  'Nintendo - Nintendo DS': game('Pokemon - Version Noire (France) (NDSi Enhanced)', 'crc 55555555', 'IRBF'),
  'Nintendo - Nintendo 3DS': game('Super Smash Bros. for Nintendo 3DS (USA) (En,Fr,Es)', 'crc 66666666', 'CTR-P-AXCE'),
  'Nintendo - GameCube': game('Super Smash Bros. Melee (Korea) (En,Ja)', 'crc 77777770', 'DL-DOL-GALE-KOR') + game('Super Smash Bros. Melee (USA) (En,Ja)', 'crc 77777771', 'DL-DOL-GALE-USA'),
  'Nintendo - Wii': game('Mario Kart Wii (Europe, Australia) (En,Fr,De,Es,It)', 'crc 88888888', 'RVL-RMCP-EUR'),
  'Sony - PlayStation': game('Final Fantasy VII (USA) (Disc 1)', 'crc 99999999', 'SCUS-94163'),
  'Sony - PlayStation 2': game('Final Fantasy X (USA, Canada)', `crc AAAAAAAA sha1 ${'AB'.repeat(20)}`, 'SLUS-20312'),
  'Sony - PlayStation Portable': game('Grand Theft Auto - Liberty City Stories (USA) (En,Fr,De,Es,It)', 'crc BBBBBBBB', 'ULUS-10041'),
  'Sega - Dreamcast': game('Sonic Adventure (USA) (En,Ja,Fr,De,Es)', 'crc CCCCCCCC', 'MK-51000'),
  'FBNeo - Arcade Games': "game (\n\tname \"Street Fighter II': Champion Edition (World 920513)\"\n\trom ( name sf2ce.zip size 1 crc 01234567 )\n)\n",
};
let downloads = 0;
const fetchImpl = async (url) => {
  const name = decodeURIComponent(url).split('/').pop().replace(/\.dat$/, '');
  downloads++;
  if (!(name in DATS)) return { ok: false, status: 404 };
  return { ok: true, text: async () => DATS[name] };
};
// Base de jaquettes : seulement les noms Switch (id de titre -> nom), comme celle fournie
const coverDb = { idTitles: (s) => (s === 'switch' ? { '0100000000010000': 'Super Mario Odyssey' } : {}), byId: () => null, exact: () => null, find: () => null };

(async () => {
  // ---------- titlematch ----------
  const idx = createTitleIndex(['donkey kong country', 'super mario world'].map((key) => ({ key, label: key, value: key })));
  assert.equal(idx.match('Donkey Kong Country 2')?.value, undefined, 'une suite n’est jamais le premier jeu');
  assert.equal(idx.match('Super Mario Wrld')?.value, 'super mario world', 'faute de frappe sans numéro');

  // ---------- lecture du contenu ----------
  assert.equal(normSerial('gamecube', 'DL-DOL-GALE-USA'), 'GALE');
  assert.equal(normSerial('wiiu', 'ALZP01'), 'ALZP');
  assert.equal(normSerial('dreamcast', 'MK-51000-50'), 'MK5100050');
  const info = async (f, s) => readRomInfo(f, s);
  assert.equal((await info(files.gba, 'gba')).crc, crcOf(gba));
  assert.equal((await info(files.gba, 'gba')).serial, 'BPEF');
  assert.equal((await info(files.nes, 'nes')).crcAlt, crcOf(nesBody), 'NES sans en-tête iNES');
  assert.equal((await info(files.snes, 'snes')).crcAlt, crcOf(snesBody), 'SNES sans en-tête de copieur');
  assert.equal((await info(files.v64, 'n64')).crcAlt, crcOf(n64), 'N64 remise en .z64');
  assert.equal((await info(files.v64, 'n64')).serial, 'NSME');
  assert.deepEqual(await info(files.zip, 'gb'), { crc: crcOf(zipped), inner: 'Tetris (World) (Rev 1)' }, 'CRC lu dans le sommaire du zip');
  const ndsInfo = await info(files.nds, 'nds');
  assert.equal(ndsInfo.serial, 'IRBF');
  assert.equal(ndsInfo.hints[0], 'Pokémon Version Noire', 'titre français de la bannière, sans l’éditeur');
  assert.equal((await info(files.n3ds, '3ds')).serial, 'CTR-P-AXCE');
  assert.equal((await info(files.gc, 'gamecube')).serial, 'GALE');
  assert.equal((await info(files.wbfs, 'wii')).serial, 'RMCP');
  assert.equal((await info(files.rvz, 'wii')).serial, 'RMCP');
  assert.equal((await info(files.cue, 'ps1')).serial, 'SCUS-94163', '.cue -> .bin brut -> SYSTEM.CNF');
  assert.equal((await info(files.ps2, 'ps2')).serial, 'SLUS-20312');
  assert.equal((await info(files.psp, 'psp')).serial, 'ULUS-10041');
  assert.equal((await info(files.chd, 'ps2')).sha1, 'AB'.repeat(20));
  assert.equal((await info(files.nsp, 'switch')).titleId, '0100000000010000', 'id de titre du ticket');
  assert.equal((await info(files.gdi, 'dreamcast')).serial, 'MK-51000');
  assert.deepEqual(await info(path.join(tmp, 'absent.gba'), 'gba'), {}, 'fichier absent : rien, sans erreur');
  assert.equal(sniffSystem(files.ps2), 'ps2');
  assert.equal(sniffSystem(files.gc), 'gamecube');
  assert.equal(sniffSystem(put('x/vide.iso', Buffer.alloc(0))), null);

  // ---------- listes officielles ----------
  const parsed = parseDat(DATS['FBNeo - Arcade Games']);
  assert.equal(parsed[0].short, 'sf2ce');
  const cacheDir = path.join(tmp, 'cache');
  const gamedb = createGameDb({ cacheDir, coverDb, fetchImpl });
  assert.equal(gamedb.get('gba'), null, 'rien avant le téléchargement');

  // ---------- identification de bout en bout ----------
  const store = createStore(memoryAdapter({}), {});
  let reads = 0;
  const readInfo = (f, s) => { reads++; return readRomInfo(f, s); };
  const id = createIdentifier({ store, cacheDir, gamedb, readInfo });
  const folders = [{ path: path.join(tmp, R), system: 'auto' }];
  const scan = () => scanLibrary(folders, { coverDb: null, identify: id.identityOf }).games;
  const byFile = (games) => Object.fromEntries(games.map((g) => [path.basename(g.path), g]));

  let games = scan();
  assert.ok(id.needsWork(games), 'avant : fichiers à lire et listes à télécharger');
  assert.equal(byFile(games)['pkmn_emer_fr_final.gba'].name, 'pkmn emer fr final', 'sans liste : nom du fichier');
  assert.equal(byFile(games)['pkmn_emer_fr_final.gba'].ident, undefined);
  const progress = [];
  assert.equal(await id.prepare(games, (p) => progress.push(p)), true);
  assert.equal(progress.at(-1).done, progress.at(-1).total);
  assert.ok(!id.needsWork(games), 'après : tout est lu');

  games = byFile(scan());
  const check = (file, name, by, title) => {
    const g = games[file];
    assert.ok(g, `jeu trouvé : ${file}`);
    assert.equal(g.name, name, `nom de ${file}`);
    assert.equal(g.ident?.by ?? null, by, `méthode pour ${file}`);
    if (title !== undefined) assert.equal(g.ident?.title ?? null, title, `titre officiel de ${file}`);
  };
  check('pkmn_emer_fr_final.gba', 'Pokemon - Version Emeraude', 'crc');
  // Hack : même code de jeu, contenu différent -> reconnu par son code, distingué par le nom de son fichier
  check('Pokemon Emeraude (Hack Turbo).gba', 'Pokemon - Version Emeraude (Hack Turbo)', 'serial', 'Pokemon - Version Emeraude (France)');
  check('smb.nes', 'Super Mario Bros.', 'crc');
  check('sfc_game_01.smc', 'Super Mario World (USA)', 'crc');
  check('mario64.v64', 'Super Mario 64', 'crc');
  check('archive.zip', 'Tetris', 'crc');
  check('nds_0042.nds', 'Pokemon - Version Noire', 'serial');
  check('smash.3ds', 'Super Smash Bros. for Nintendo 3DS', 'serial');
  check('disque 1.iso', 'Super Smash Bros. Melee', 'serial', 'Super Smash Bros. Melee (USA) (En,Ja)');
  check('mkw.wbfs', 'Mario Kart Wii', 'serial');
  check('mkw2.rvz', 'Mario Kart Wii', 'serial');
  check('disc1.cue', 'Final Fantasy VII', 'serial');
  check('mystere.iso', 'Final Fantasy X', 'serial');
  assert.equal(games['mystere.iso'].system, 'ps2', 'console reconnue par le contenu');
  check('gta.iso', 'Grand Theft Auto - Liberty City Stories', 'serial');
  check('ffx.chd', 'Final Fantasy X', 'crc');
  check('odyssey_final.nsp', 'Super Mario Odyssey', 'id');
  check('disc.gdi', 'Sonic Adventure', 'serial');
  check('sf2ce.zip', "Street Fighter II': Champion Edition", 'id');
  // Nom seulement ressemblant : le nom du fichier reste, la proposition est gardée pour vérification
  check('Donkey Kong Country 2 (Fr).sfc', 'Donkey Kong Country 2', 'guess', "Donkey Kong Country 2 - Diddy's Kong Quest (Europe) (En,Fr,De)");
  check('Super Mario Bros 3.sfc', 'Super Mario Bros 3', null, null);
  check('Mon Super Homebrew.sfc', 'Mon Super Homebrew', null, null);

  // Deux versions différentes du même titre (USA / Europe) : les étiquettes du nom officiel les distinguent ;
  // deux copies de la même version : rien à ajouter (aucune étiquette dans leurs noms de fichiers)
  assert.equal(games['sfc_game_01.smc'].name, 'Super Mario World (USA)');
  assert.equal(games['smw_eu.sfc'].name, 'Super Mario World (Europe, Rev 1)');
  assert.deepEqual([games['mkw.wbfs'].name, games['mkw2.rvz'].name], ['Mario Kart Wii', 'Mario Kart Wii']);

  // Choix à la main
  id.choose(files.smb3, 'Super Mario All-Stars (Europe)');
  check('Super Mario Bros 3.sfc', 'Super Mario Bros 3', null); // pas encore rescanné
  games = byFile(scan());
  check('Super Mario Bros 3.sfc', 'Super Mario All-Stars', 'manual');
  id.choose(files.gba, '');
  games = byFile(scan());
  check('pkmn_emer_fr_final.gba', 'pkmn emer fr final', 'manual', null);
  id.choose(files.gba, null);
  games = byFile(scan());
  check('pkmn_emer_fr_final.gba', 'Pokemon - Version Emeraude', 'crc');
  assert.ok(id.search('snes', 'donkey').some((t) => t.startsWith('Donkey Kong Country 2')), 'recherche');

  // Cache : un nouveau lancement ne relit aucun fichier ni ne retélécharge les listes
  const before = { reads, downloads };
  const id2 = createIdentifier({ store, cacheDir, gamedb: createGameDb({ cacheDir, coverDb, fetchImpl }), readInfo });
  const again = scanLibrary(folders, { coverDb: null, identify: id2.identityOf }).games;
  assert.ok(!id2.needsWork(again), 'rien à refaire');
  await id2.prepare(again);
  assert.deepEqual({ reads, downloads }, before, 'aucune relecture');
  assert.equal(byFile(again)['smb.nes'].name, 'Super Mario Bros.');
  // Fichier modifié : relu
  fs.writeFileSync(files.nes, Buffer.concat([nes, Buffer.alloc(16)]));
  const changed = scanLibrary(folders, { coverDb: null, identify: id2.identityOf }).games;
  assert.ok(id2.needsWork(changed));
  await id2.prepare(changed);
  assert.equal(reads, before.reads + 1, 'seul le fichier modifié est relu');

  // Hors ligne au premier lancement : noms de fichiers, sans erreur ; on réessaie plus tard
  const offline = createGameDb({ cacheDir: path.join(tmp, 'cache-offline'), coverDb, fetchImpl: async () => { throw new Error('hors ligne'); } });
  const id3 = createIdentifier({ store: createStore(memoryAdapter({}), {}), cacheDir: path.join(tmp, 'cache-offline'), gamedb: offline });
  const g3 = scanLibrary(folders, { coverDb: null, identify: id3.identityOf }).games;
  await id3.prepare(g3);
  assert.equal(byFile(scanLibrary(folders, { coverDb: null, identify: id3.identityOf }).games)['smb.nes'].name, 'smb');
  assert.equal(offline.stale('nes'), false, 'pas de nouvel essai tout de suite après un échec');

  fs.rmSync(tmp, { recursive: true, force: true });
  console.log('✓ Identification des jeux : tout passe');
})().catch((e) => { console.error(e); process.exit(1); });

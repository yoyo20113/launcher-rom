// Shop : lecture d'un faux serveur de ROMs (listing HTML et JSON) puis téléchargement.
const fs = require('fs');
const os = require('os');
const path = require('path');
const http = require('http');
const assert = require('assert');
const romshop = require('../lib/romshop');

const tmp = fs.mkdtempSync(path.join(os.tmpdir(), 'launcher-romshop-'));
const serveRoot = path.join(tmp, 'serveur');
const put = (rel, content = 'x') => { const p = path.join(serveRoot, rel); fs.mkdirSync(path.dirname(p), { recursive: true }); fs.writeFileSync(p, content); };

put('roms/Super Mario World (USA).sfc', Buffer.alloc(50000, 1));
put('roms/snes/Zelda.zip', 'zip');                     // .zip -> console d'après le dossier
put('roms/PS1/Final Fantasy VII/FF7 (Disc 1).cue', 'FILE "FF7 (Disc 1).bin" BINARY');
put('roms/PS1/Final Fantasy VII/FF7 (Disc 1).bin', Buffer.alloc(2000, 2));
put('roms/inconnu.zip', 'zip');                        // console impossible à deviner
put('roms/notes.txt', 'pas une rom');
put('secret.sfc', 'hors du dossier');                  // au-dessus du dossier de départ : ignoré

// Listing façon `python -m http.server`, ou JSON nginx avec ?json
const server = http.createServer((req, res) => {
  const u = new URL(req.url, 'http://x');
  const rel = decodeURIComponent(u.pathname);
  const p = path.join(serveRoot, rel);
  if (!p.startsWith(serveRoot) || !fs.existsSync(p)) { res.writeHead(404); return res.end(); }
  if (fs.statSync(p).isDirectory()) {
    if (!rel.endsWith('/')) { res.writeHead(301, { Location: `${u.pathname}/` }); return res.end(); }
    const entries = fs.readdirSync(p, { withFileTypes: true });
    if (req.headers.accept === 'application/json' || u.searchParams.has('json')) {
      res.writeHead(200, { 'Content-Type': 'application/json' });
      return res.end(JSON.stringify(entries.map((e) => ({ name: e.name, type: e.isDirectory() ? 'directory' : 'file', size: e.isFile() ? fs.statSync(path.join(p, e.name)).size : undefined }))));
    }
    res.writeHead(200, { 'Content-Type': 'text/html; charset=utf-8' });
    return res.end(`<html><body><a href="../">Parent</a><a href="?C=N;O=D">Nom</a>${entries.map((e) => `<a href="${encodeURIComponent(e.name)}${e.isDirectory() ? '/' : ''}">${e.name}</a>`).join('')}<a href="/secret.sfc">x</a></body></html>`);
  }
  const data = fs.readFileSync(p);
  res.writeHead(200, { 'Content-Length': data.length });
  res.end(data);
});

(async () => {
  await new Promise((r) => server.listen(0, '127.0.0.1', r));
  const base = `http://127.0.0.1:${server.address().port}`;
  try {
    // --- HTML (sans « / » final, avec redirection) ---
    const { roms } = await romshop.listServer(`${base}/roms`);
    const byFile = Object.fromEntries(roms.map((r) => [r.file, r]));
    assert.deepStrictEqual(Object.keys(byFile).sort(), ['FF7 (Disc 1).cue', 'Super Mario World (USA).sfc', 'Zelda.zip', 'inconnu.zip']);
    assert.strictEqual(byFile['Super Mario World (USA).sfc'].system, 'snes');
    assert.strictEqual(byFile['Super Mario World (USA).sfc'].name, 'Super Mario World');
    assert.strictEqual(byFile['Zelda.zip'].system, 'snes');
    assert.strictEqual(byFile['FF7 (Disc 1).cue'].system, 'ps1');
    assert.strictEqual(byFile['FF7 (Disc 1).cue'].parts.length, 2, 'la piste .bin part avec le .cue');
    assert.strictEqual(byFile['inconnu.zip'].system, null);

    // --- JSON (nginx autoindex_format json) : tailles connues ---
    const json = await romshop.listServer(`${base}/roms/?json`);
    assert.strictEqual(json.roms.length, 4);
    assert.strictEqual(json.roms.find((r) => r.file.endsWith('.sfc')).size, 50000);

    // --- Liste JSON simple ---
    assert.strictEqual(romshop.linksFromJson({ roms: ['snes/a b.sfc'] })[0].href, 'snes/a%20b.sfc');

    // --- Téléchargement ---
    const dest = path.join(tmp, 'ROMs');
    const folders = [{ path: dest, system: 'auto' }];
    const mario = byFile['Super Mario World (USA).sfc'];
    const ticks = [];
    const r1 = await romshop.downloadRom(mario, romshop.destinationFor(folders, mario.system), { serverUrl: `${base}/roms`, onProgress: (p) => ticks.push(p) });
    assert.strictEqual(r1.path, path.join(dest, 'snes', 'Super Mario World (USA).sfc'));
    assert.strictEqual(fs.statSync(r1.path).size, 50000);
    assert.strictEqual(ticks.at(-1).pct, 100);
    assert.ok(!fs.existsSync(`${r1.path}.part`));
    const again = await romshop.downloadRom(mario, path.join(dest, 'snes'), { serverUrl: `${base}/roms` });
    assert.strictEqual(again.skipped, true);

    const ff7 = byFile['FF7 (Disc 1).cue'];
    const r2 = await romshop.downloadRom(ff7, romshop.destinationFor(folders, 'ps1'), { serverUrl: `${base}/roms` });
    assert.ok(fs.existsSync(path.join(dest, 'ps1', 'FF7 (Disc 1)', 'FF7 (Disc 1).bin')));
    assert.ok(r2.path.endsWith('FF7 (Disc 1).cue'));

    // Le jeu téléchargé est bien vu par le scan de la bibliothèque
    const { scanLibrary } = require('../lib/scanner');
    const games = scanLibrary(folders, { coverDb: null }).games;
    assert.ok(games.some((g) => g.system === 'snes' && g.file === 'Super Mario World (USA).sfc'));
    assert.ok(games.some((g) => g.system === 'ps1' && g.file === 'FF7 (Disc 1).cue'));

    // Fichier manquant : rien de laissé derrière
    await assert.rejects(romshop.downloadRom({ ...mario, file: 'absent.sfc', parts: [{ url: `${base}/roms/absent.sfc`, file: 'absent.sfc' }] }, dest, { serverUrl: `${base}/roms` }), /HTTP 404/);
    assert.ok(!fs.existsSync(path.join(dest, 'absent.sfc.part')));

    // Lien hors du serveur refusé
    await assert.rejects(romshop.downloadRom({ ...mario, file: 'y.sfc', parts: [{ url: 'http://ailleurs.example/y.sfc', file: 'y.sfc' }] }, dest, { serverUrl: `${base}/roms` }), /hors du serveur/);

    // Adresses
    assert.throws(() => romshop.parseServerUrl('ftp://x/'), /http/);
    const auth = romshop.parseServerUrl('192.168.1.2:8080/roms/');
    assert.strictEqual(auth.url.href, 'http://192.168.1.2:8080/roms/');
    const cred = romshop.parseServerUrl('http://moi:secret@nas/roms/');
    assert.strictEqual(cred.url.href, 'http://nas/roms/');
    assert.strictEqual(cred.headers.Authorization, `Basic ${Buffer.from('moi:secret').toString('base64')}`);
    assert.strictEqual(romshop.safeFileName('a:b?.sfc'), 'a_b_.sfc');
    await assert.rejects(romshop.listServer(`${base}/rien/`), /HTTP 404/);

    console.log('romshop : OK');
  } finally {
    server.close();
    fs.rmSync(tmp, { recursive: true, force: true });
  }
})().catch((e) => { console.error(e); process.exit(1); });

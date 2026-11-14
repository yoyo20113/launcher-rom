// Version installée : le launcher se relance lui-même avec --build-covers pour construire la base de jaquettes
// (le script ne peut pas être lancé à part, il est dans l'archive de l'app). Rien d'autre ne démarre.
if (process.argv.includes('--build-covers')) {
  require('./scripts/fetch-covers');
  return;
}

const { app, BrowserWindow, ipcMain, dialog, shell, safeStorage } = require('electron');
const fs = require('fs');
const path = require('path');
const { spawn } = require('child_process');

// Mêmes données en version installée (nom « Launcher ROM ») qu'avec `npm start` (nom du package : launcher-rom),
// sauf si --user-data-dir est donné (essais à côté de l'app habituelle)
if (!app.commandLine.hasSwitch('user-data-dir')) app.setPath('userData', path.join(app.getPath('appData'), 'launcher-rom'));
const { SYSTEMS, byId } = require('./lib/systems');
const { scanLibrary } = require('./lib/scanner');
const { detectEmulators, launch, PRESETS } = require('./lib/emulators');
const { createStore, fileAdapter } = require('./lib/store');
const { createRegistry } = require('./lib/registry');
const installer = require('./lib/installer');
const romshop = require('./lib/romshop');
const decrypt3ds = require('./lib/decrypt3ds');
const extras = require('./lib/extras');
const userdata = require('./lib/userdata');
const saves = require('./lib/saves');
const savefolder = require('./lib/savefolder');
const { createGameMeta } = require('./lib/gamemeta');
const gamelists = require('./lib/gamelists');
const { createRetroAchievements } = require('./lib/retroachievements');
const { createRaConnect } = require('./lib/raconnect');
const { createGameContent } = require('./lib/gamecontent');
const cheatInstall = require('./lib/cheatinstall');
const { createMods } = require('./lib/mods');
const modFolders = require('./lib/modfolders');
const { createCoverDb, DEFAULT_DIR: REPO_COVERS_DIR } = require('./lib/coverdb');
const { createGameDb } = require('./lib/gamedb');
const { createIdentifier } = require('./lib/identify');

const CONFIG_PATH = path.join(app.getPath('userData'), 'config.json');
const DEFAULT_CONFIG = {
  romFolders: [],
  emulators: [],
  defaults: {},
  stats: {},
  installed: {}, // id du catalogue -> { version, dir, date }
  installRoot: path.join(app.getPath('userData'), 'emulateurs'),
};

const store = createStore(fileAdapter(CONFIG_PATH), DEFAULT_CONFIG);
const config = store.data; // objet vivant, partagé avec le registre
const registry = createRegistry(store);
const gameMeta = createGameMeta(store, path.join(app.getPath('userData'), 'covers'));
const retro = createRetroAchievements({ store, cacheDir: path.join(app.getPath('userData'), 'cache') });
const mods = createMods({ store, dir: path.join(app.getPath('userData'), 'mods') });
const content = createGameContent({ store, cacheDir: path.join(app.getPath('userData'), 'cache') });
// Identification des jeux (nom officiel d'après le contenu de la ROM), voir lib/identify.js
// Base de jaquettes : à côté du code avec `npm start` (setup.bat / npm run covers), dans les données de l'app
// en version installée (téléchargée depuis les réglages, trop lourde pour l'installeur).
const COVERS_DIR = app.isPackaged ? path.join(app.getPath('userData'), 'jaquettes') : REPO_COVERS_DIR;
const coverDb = createCoverDb(COVERS_DIR);
const gamedb = createGameDb({ cacheDir: path.join(app.getPath('userData'), 'cache'), coverDb });
const identifier = createIdentifier({ store, cacheDir: path.join(app.getPath('userData'), 'cache'), gamedb });
// Compte RetroAchievements des émulateurs : jeton chiffré par Windows (le mot de passe n'est jamais gardé).
// Le chiffrement d'Electron est asynchrone (encryptString / decryptString sont dépréciés) : le jeton est déchiffré
// une fois au démarrage (primeToken) et gardé en mémoire, le reste du code le lit de façon synchrone.
const tokens = new Map(); // jeton chiffré (base64) -> jeton en clair
async function encryptToken(plain) {
  if (!(await safeStorage.isAsyncEncryptionAvailable())) throw new Error('Chiffrement Windows indisponible.');
  const enc = (await safeStorage.encryptStringAsync(plain)).toString('base64');
  tokens.set(enc, plain);
  return enc;
}
async function primeToken(encrypted) {
  if (!encrypted || tokens.has(encrypted)) return;
  try {
    const { result, shouldReEncrypt } = await safeStorage.decryptStringAsync(Buffer.from(encrypted, 'base64'));
    tokens.set(encrypted, result);
    // Clé de chiffrement renouvelée : on re-chiffre le jeton avec la nouvelle
    if (shouldReEncrypt) store.update({ raLogin: { ...config.raLogin, token: await encryptToken(result) } });
  } catch { /* jeton illisible (autre compte Windows...) : il faudra se reconnecter */ }
}
const raConnect = createRaConnect({
  store,
  protect: {
    encrypt: encryptToken,
    decrypt: (s) => {
      if (!tokens.has(s)) throw new Error('Jeton pas encore déchiffré.');
      return tokens.get(s);
    },
  },
});
const saveConfig = () => store.update({});

let win;
function createWindow() {
  win = new BrowserWindow({
    width: 1280,
    height: 800,
    minWidth: 820,
    minHeight: 520,
    backgroundColor: '#101218',
    title: 'Launcher ROM',
    autoHideMenuBar: true,
    webPreferences: {
      preload: path.join(__dirname, 'preload.js'),
      contextIsolation: true,
      nodeIntegration: false,
    },
  });
  win.loadFile(path.join(__dirname, 'renderer', 'index.html'));
  win.webContents.on('before-input-event', (_e, input) => {
    if (input.type === 'keyDown' && input.key === 'F11') win.setFullScreen(!win.isFullScreen());
    if (input.type === 'keyDown' && input.key === 'F12') win.webContents.toggleDevTools();
  });
}

// ---------- IPC ----------
ipcMain.handle('app:init', () => ({
  config,
  systems: SYSTEMS.map(({ id, name, color, ext, shared }) => ({ id, name, color, ext, shared })),
  presets: PRESETS.map((p) => ({ name: p.name, systems: p.systems, args: p.args })),
  configPath: CONFIG_PATH,
}));

// Les émulateurs, défauts et stats passent par le registre ; ici seulement les réglages simples.
ipcMain.handle('config:save', (_e, partial) => {
  const { romFolders, installRoot } = partial || {};
  store.update({ ...(romFolders && { romFolders }), ...(installRoot && { installRoot }) });
  return config;
});

ipcMain.handle('registry:update', (_e, id, patch) => {
  registry.update(id, patch, { defer: true });
  if (patch?.exe) raConnect.sync(config.emulators.find((e) => e.id === id)); // exécutable choisi à la main
  return config;
});
ipcMain.handle('registry:importIfInstalled', (_e, id) => ({ result: registry.importIfInstalled(id), config }));
ipcMain.handle('registry:remove', (_e, id) => {
  registry.remove(id);
  return config;
});
/**
 * Retire un émulateur (toutes ses entrées) du launcher. S'il vient du catalogue, l'enregistrement
 * d'installation est oublié ; les fichiers ne sont effacés que si deleteFiles (et uniquement
 * dans le dossier d'installation du launcher).
 */
ipcMain.handle('emulators:removeAll', (_e, { ids, installedId, deleteFiles }) => {
  for (const id of ids) registry.remove(id);
  let filesError = null;
  const inst = installedId && config.installed?.[installedId];
  if (inst) {
    if (deleteFiles && inst.dir) {
      const root = path.resolve(config.installRoot);
      const dir = path.resolve(inst.dir);
      if (dir.toLowerCase().startsWith((root + path.sep).toLowerCase())) {
        try { fs.rmSync(dir, { recursive: true, force: true }); } catch (err) { filesError = err.message; }
      } else filesError = "Dossier hors du dossier d'installation : non supprimé.";
    }
    const { [installedId]: _gone, ...rest } = config.installed;
    store.update({ installed: rest });
  }
  return { config, filesError };
});

ipcMain.handle('registry:setDefault', (_e, system, id) => {
  registry.setDefault(system, id);
  return config;
});

const scan = () => scanLibrary(config.romFolders, { coverDb, identify: identifier.identityOf });

// Fichiers pas encore lus / listes officielles manquantes : en tâche de fond, puis l'interface rescanne.
let identifying = null;
let identifyAgain = false;
function identifyInBackground(games) {
  if (identifying) { identifyAgain = true; return; }
  if (!identifier.needsWork(games)) return;
  const send = (ch, p) => win && !win.isDestroyed() && win.webContents.send(ch, p);
  identifying = identifier.prepare(games, (p) => send('library:identifyProgress', p))
    .then((changed) => { if (changed) send('library:identified'); })
    .catch((err) => console.error('Identification :', err))
    .finally(() => {
      identifying = null;
      send('library:identifyProgress', null);
      if (identifyAgain) { identifyAgain = false; identifyInBackground(scan().games); }
    });
}

ipcMain.handle('library:scan', () => {
  const r = scan();
  identifyInBackground(r.games);
  return { ...r, identifying: !!identifying };
});

// ---------- Base de jaquettes (scripts/fetch-covers.js, dans un processus à part) ----------
const COVER_SYSTEMS = 20; // consoles traitées par fetch-covers.js (19 de libretro-thumbnails + Switch)
const coverSystemsBuilt = () => {
  try {
    return fs.readdirSync(COVERS_DIR).filter((d) => fs.existsSync(path.join(COVERS_DIR, d, 'index.json'))).length;
  } catch {
    return 0;
  }
};
let coversJob = null;
let coversChild = null; // arrêté si on quitte le launcher (il reprendra au prochain téléchargement)
ipcMain.handle('covers:info', () => ({ dir: COVERS_DIR, built: coverSystemsBuilt(), total: COVER_SYSTEMS, running: !!coversJob }));
ipcMain.handle('covers:build', (e) => {
  if (coversJob) return coversJob;
  const send = (p) => !e.sender.isDestroyed() && e.sender.send('covers:progress', p);
  // En version installée, l'exe du launcher fait tourner le script (voir --build-covers en haut du fichier)
  const args = app.isPackaged ? ['--build-covers'] : [path.join(__dirname, 'scripts', 'fetch-covers.js')];
  coversJob = new Promise((resolve) => {
    let done = 0;
    let failed = 0;
    let rest = '';
    const child = spawn(process.execPath, [...args, '--out', COVERS_DIR], { windowsHide: true, stdio: ['ignore', 'pipe', 'pipe'] });
    coversChild = child;
    const onLine = (line) => {
      const m = line.match(/^\[([\w]+)\] (.*)$/);
      if (!m) return;
      if (/^\d+ jaquettes/.test(m[2])) done++;
      else if (m[2].startsWith('ERREUR')) { done++; failed++; }
      send({ done, total: COVER_SYSTEMS, system: m[1], text: m[2] });
    };
    child.stdout.on('data', (chunk) => {
      const lines = (rest + chunk).split(/\r?\n/);
      rest = lines.pop();
      lines.forEach(onLine);
    });
    child.stderr.on('data', (chunk) => console.warn('Jaquettes :', String(chunk).trim()));
    child.on('error', (err) => resolve({ ok: false, error: err.message }));
    child.on('close', (code) => {
      if (rest) onLine(rest);
      if (code === 0) return resolve({ ok: true, built: coverSystemsBuilt() });
      const why = failed ? `${failed} console${failed > 1 ? 's' : ''} en erreur` : 'Téléchargement interrompu';
      resolve({ ok: false, error: `${why} : relance pour réessayer, il reprend où il s'est arrêté.`, built: coverSystemsBuilt() });
    });
  }).finally(() => { coversJob = null; coversChild = null; });
  return coversJob;
});
// « Ce n'est pas le bon jeu ? » : recherche dans la liste officielle de la console, puis choix
ipcMain.handle('identity:search', (_e, { system, query }) => identifier.search(system, query));
ipcMain.handle('identity:choose', (_e, { gamePath, title }) => {
  identifier.choose(gamePath, title);
  return config;
});

ipcMain.handle('fs:exists', (_e, paths) => paths.map((p) => !!p && fs.existsSync(p)));

ipcMain.handle('dialog:folder', async (_e, title) => {
  const r = await dialog.showOpenDialog(win, { title, properties: ['openDirectory'] });
  return r.canceled ? null : r.filePaths[0];
});

ipcMain.handle('dialog:exe', async () => {
  const r = await dialog.showOpenDialog(win, {
    title: "Choisir l'exécutable de l'émulateur",
    properties: ['openFile'],
    filters: [{ name: 'Programmes', extensions: ['exe', 'bat', 'cmd'] }, { name: 'Tous', extensions: ['*'] }],
  });
  return r.canceled ? null : r.filePaths[0];
});

ipcMain.handle('emulators:detect', (_e, folder) => {
  const { added, merged } = registry.addDetected(detectEmulators(folder));
  return { added, merged, ra: raConnect.syncAll(added), config };
});

// ---------- Émulateurs fournis ----------
ipcMain.handle('catalog:list', () => installer.catalogForUi());

// Dernières versions connues, gardées 30 min (l'API GitHub limite à 60 requêtes/heure)
const latestCache = new Map(); // id -> { at, latest?, error? }
const CACHE_MS = 30 * 60 * 1000;

/** Pour chaque émulateur installé : { latest, upToDate } ou { error } */
ipcMain.handle('catalog:check', async (_e, force) => {
  const ids = Object.keys(config.installed || {});
  const out = {};
  await Promise.all(ids.map(async (id) => {
    let c = latestCache.get(id);
    if (force || !c || Date.now() - c.at > CACHE_MS) {
      try {
        c = { at: Date.now(), latest: await installer.latestVersion(id) };
      } catch (err) {
        c = { at: Date.now() - CACHE_MS + 60_000, error: err.message }; // réessaie au bout d'1 min
      }
      latestCache.set(id, c);
    }
    out[id] = c.error ? { error: c.error } : { latest: c.latest, upToDate: installer.isUpToDate(config.installed[id], c.latest) };
  }));
  return out;
});

const installing = new Set();
ipcMain.handle('catalog:install', async (e, id) => {
  if (installing.has(id)) return { ok: false, error: 'Installation déjà en cours.' };
  installing.add(id);
  const send = (p) => !e.sender.isDestroyed() && e.sender.send('install:progress', { id, ...p });
  try {
    const { version, build, dir, emulators } = await installer.install(id, config.installRoot, send);
    latestCache.set(id, { at: Date.now(), latest: { version, build } });
    if (!emulators.length) throw new Error("L'archive a été extraite mais aucun exécutable reconnu n'a été trouvé.");
    const { added } = registry.addDetected(emulators);
    store.update({ installed: { ...config.installed, [id]: { version, build, dir, date: Date.now() } } });
    return { ok: true, version, added, ra: raConnect.syncAll(added), config };
  } catch (err) {
    send({ phase: 'Erreur', pct: null });
    return { ok: false, error: err.message };
  } finally {
    installing.delete(id);
  }
});

// ---------- Shop : ROMs d'un serveur (voir lib/romshop.js) ----------
ipcMain.handle('shop:list', async (_e, url) => {
  try {
    const { roms, pages, truncated } = await romshop.listServer(url);
    store.update({ shopUrl: String(url).trim() });
    return { ok: true, roms, pages, truncated };
  } catch (err) {
    return { ok: false, error: err.message };
  }
});

// Une ROM à la fois : les suivantes attendent leur tour
let shopQueue = Promise.resolve();
ipcMain.handle('shop:install', (e, { rom, system }) => {
  const send = (p) => !e.sender.isDestroyed() && e.sender.send('shop:progress', { id: rom.id, ...p });
  send({ phase: 'queued' });
  const job = shopQueue.then(async () => {
    try {
      let dest = romshop.destinationFor(config.romFolders, system);
      if (!dest) {
        const r = await dialog.showOpenDialog(win, { title: 'Où ranger les jeux téléchargés ?', properties: ['openDirectory', 'createDirectory'] });
        if (r.canceled) return { ok: false, error: 'Aucun dossier de ROMs choisi.' };
        store.update({ romFolders: [...config.romFolders, { path: r.filePaths[0], system: 'auto' }] });
        dest = romshop.destinationFor(config.romFolders, system);
      }
      send({ phase: 'download', pct: 0 });
      const res = await romshop.downloadRom(rom, dest, { serverUrl: config.shopUrl, onProgress: (p) => send({ phase: 'download', ...p }) });
      return { ok: true, ...res, config };
    } catch (err) {
      return { ok: false, error: err.message };
    }
  });
  shopQueue = job;
  return job;
});

/** Ouvre l'émulateur seul (sans ROM), pour ses propres réglages. */
function openEmulator(emu) {
  if (!emu || !emu.exe || !fs.existsSync(emu.exe)) return { ok: false, error: 'Exécutable introuvable.' };
  raConnect.sync(emu);
  try {
    const child = require('child_process').spawn(emu.exe, [], { cwd: path.dirname(emu.exe), detached: true, stdio: 'ignore' });
    child.once('error', () => {});
    child.unref();
    return { ok: true, emulator: emu.name };
  } catch (err) {
    return { ok: false, error: err.message };
  }
}
ipcMain.handle('emulators:open', (_e, id) => openEmulator(config.emulators.find((x) => x.id === id)));

// ---------- Menu clic droit d'un jeu ----------
ipcMain.handle('game:setName', (_e, { gamePath, name }) => {
  gameMeta.setName(gamePath, name);
  return config;
});
ipcMain.handle('game:pickCover', async (_e, gamePath) => {
  const r = await dialog.showOpenDialog(win, {
    title: 'Choisir une image pour ce jeu',
    properties: ['openFile'],
    filters: [{ name: 'Images', extensions: ['png', 'jpg', 'jpeg', 'webp'] }],
  });
  if (r.canceled) return { ok: false, canceled: true, config };
  try {
    gameMeta.setCover(gamePath, r.filePaths[0]);
    return { ok: true, config };
  } catch (err) {
    return { ok: false, error: err.message, config };
  }
});
ipcMain.handle('game:setFavorite', (_e, { gamePath, value }) => {
  gameMeta.toggleFavorite(gamePath, !!value);
  return config;
});
// Statut, note et collections : l'interface ne donne que le jeu ; en cas d'erreur la config est renvoyée avec le message
const metaCall = (fn) => (_e, arg = {}) => {
  try {
    const value = fn(arg);
    return { ok: true, value, config };
  } catch (err) {
    return { ok: false, error: err.message, config };
  }
};
ipcMain.handle('game:setStatus', metaCall(({ gamePath, status }) => gameMeta.setStatus(gamePath, status)));
ipcMain.handle('game:setNotes', metaCall(({ gamePath, text }) => gameMeta.setNotes(gamePath, text)));
ipcMain.handle('game:setVersionChoice', metaCall(({ group, gamePath }) => gameMeta.setVersionChoice(group, gamePath)));
ipcMain.handle('game:setRating', metaCall(({ gamePath, rating }) => gameMeta.setRating(gamePath, rating)));
ipcMain.handle('collection:create', metaCall(({ name, gamePath }) => {
  const n = gameMeta.createCollection(name);
  if (gamePath) gameMeta.setInCollection(gamePath, n, true);
  return n;
}));
ipcMain.handle('collection:rename', metaCall(({ name, to }) => gameMeta.renameCollection(name, to)));
ipcMain.handle('collection:delete', metaCall(({ name }) => gameMeta.deleteCollection(name)));
ipcMain.handle('collection:toggle', metaCall(({ gamePath, name, value }) => gameMeta.setInCollection(gamePath, name, !!value)));
// Succès RetroAchievements : l'interface ne donne que le jeu ; la clé API ne quitte jamais ce processus
ipcMain.handle('ra:status', () => ({ user: config.retroAchievements?.user || '', hasKey: !!config.retroAchievements?.key }));
ipcMain.handle('ra:save', async (_e, { user, key }) => {
  const u = String(user || '').trim();
  const k = String(key || '').trim() || config.retroAchievements?.key || '';
  if (!u && !k) {
    store.update({ retroAchievements: {} });
    retro.forget();
    return { ok: true, cleared: true };
  }
  const r = await retro.test(u, k);
  if (r.ok) { store.update({ retroAchievements: { user: u, key: k } }); retro.forget(); }
  return r;
});
ipcMain.handle('ra:game', (_e, game) => retro.forGame(game));
// Connexion des émulateurs : le mot de passe ne sert qu'à obtenir le jeton, il n'est pas gardé
ipcMain.handle('ra:connectStatus', () => ({ ...raConnect.status(), emulators: raConnect.syncAll() }));
ipcMain.handle('ra:connect', async (_e, { user, password }) => {
  try {
    return await raConnect.login(user, password);
  } catch (err) {
    return { ok: false, error: err.message };
  }
});
ipcMain.handle('ra:disconnect', () => { raConnect.logout(); return { ok: true }; });
ipcMain.handle('game:clearCover', (_e, gamePath) => {
  gameMeta.clearCover(gamePath);
  return config;
});
// Page d'un jeu : taille sur le disque (un .cue/.gdi/.m3u compte aussi les fichiers qu'il référence)
function diskSize(file, depth = 0) {
  let size = fs.statSync(file).size;
  const ext = path.extname(file).toLowerCase();
  if (depth > 1 || !['.cue', '.gdi', '.m3u'].includes(ext)) return size;
  const refs = new Set();
  for (const line of fs.readFileSync(file, 'utf8').split(/\r?\n/)) {
    const m = ext === '.cue' ? line.match(/^\s*FILE\s+"([^"]+)"/i)
      : ext === '.gdi' ? line.match(/^\s*\d+\s+\d+\s+\d+\s+\d+\s+(?:"([^"]+)"|(\S+))/)
      : line.trim() && !line.trim().startsWith('#') ? [null, line.trim()] : null;
    const ref = m && (m[1] || m[2]);
    if (ref) refs.add(path.resolve(path.dirname(file), ref));
  }
  for (const f of refs) { try { size += diskSize(f, depth + 1); } catch {} }
  return size;
}
ipcMain.handle('game:info', (_e, gamePath) => {
  try {
    return { exists: true, size: diskSize(gamePath) };
  } catch {
    return { exists: fs.existsSync(gamePath) };
  }
});
ipcMain.handle('game:reveal', (_e, gamePath) => shell.showItemInFolder(gamePath));

// « Contenu pour ce jeu » : manuel numérisé et codes de triche
ipcMain.handle('content:cheats', (_e, game) => content.cheats(game));
ipcMain.handle('content:manual', (_e, game) => content.manual(game));
const manualWindows = new Map(); // fichier ou adresse -> fenêtre déjà ouverte
ipcMain.handle('content:openManual', async (_e, { game, id, title }) => {
  try {
    const { file, url } = await content.manualFile(game, id);
    const key = file || url;
    const open = manualWindows.get(key);
    if (open && !open.isDestroyed()) { open.focus(); return { ok: true }; }
    const w = new BrowserWindow({
      width: 980,
      height: 860,
      backgroundColor: '#101218',
      title: `Manuel — ${title || game.name}`,
      autoHideMenuBar: true,
      webPreferences: { plugins: true, contextIsolation: true, nodeIntegration: false, sandbox: true }, // plugins : lecteur PDF de Chromium
    });
    w.on('page-title-updated', (e) => e.preventDefault());
    // Liens du manuel / de la liseuse : dans le navigateur, pas dans l'appli
    w.webContents.setWindowOpenHandler(({ url: u }) => { if (/^https?:/.test(u)) shell.openExternal(u); return { action: 'deny' }; });
    manualWindows.set(key, w);
    w.on('closed', () => manualWindows.delete(key));
    if (file) await w.loadFile(file); else await w.loadURL(url);
    return { ok: true };
  } catch (e) {
    return { ok: false, error: e.message };
  }
});
ipcMain.handle('content:pickManual', async (_e, gamePath) => {
  const r = await dialog.showOpenDialog(win, { title: 'Choisir le manuel (PDF)', properties: ['openFile'], filters: [{ name: 'PDF', extensions: ['pdf'] }] });
  if (r.canceled || !r.filePaths[0]) return { ok: false };
  content.setManual(gamePath, r.filePaths[0]);
  return { ok: true };
});
ipcMain.handle('content:clearManual', (_e, gamePath) => { content.setManual(gamePath, null); return { ok: true }; });

// Codes de triche ajoutés directement dans l'émulateur : celui choisi pour la console,
// sinon (plusieurs émulateurs sans défaut) le premier qui sait les recevoir.
function cheatEmulator(system, emulatorId) {
  const pref = emuById(emulatorId) || emuById(config.defaults[system]);
  if (pref) return pref;
  const list = config.emulators.filter((e) => e.systems.includes(system));
  return list.find((e) => cheatInstall.supports(e)) || list[0] || null;
}
ipcMain.handle('cheats:state', (_e, { game, emulatorId }) => {
  const emu = cheatEmulator(game.system, emulatorId);
  if (!emu) return { emulator: null, supported: false, active: [] };
  return { emulator: emu.name, supported: cheatInstall.supports(emu), active: cheatInstall.activeCheats(emu, game.path) };
});
ipcMain.handle('cheats:use', (_e, { game, emulatorId, cheat, on }) => {
  const emu = cheatEmulator(game.system, emulatorId);
  if (!emu) return { ok: false, error: 'Aucun émulateur configuré pour cette console.' };
  try {
    return { ok: true, emulator: emu.name, ...cheatInstall.useCheat(emu, game.path, cheat, on) };
  } catch (e) {
    return { ok: false, emulator: emu.name, error: e.message };
  }
});

// Mods d'un jeu, voir lib/mods.js : patchs IPS / BPS / UPS (appliqués à une copie de la ROM au lancement)
// et dossiers romfs / exefs / cheats (copiés chez l'émulateur Switch / 3DS quand on les active).
function modEmulator(system) {
  const pref = emuById(config.defaults[system]);
  if (pref && modFolders.supports(pref)) return pref;
  const emu = config.emulators.find((e) => e.systems.includes(system) && modFolders.supports(e));
  if (!emu) throw new Error('Les mods en dossier ne marchent pas encore avec les émulateurs de cette console (Switch : Ryujinx, Yuzu et forks ; 3DS : Azahar / Citra).');
  return emu;
}
const modsReply = (gamePath, error, extra = {}) => ({ ok: !error, error, mods: mods.list(gamePath), ...extra });
const modCall = (fn) => async (_e, arg) => {
  try {
    return modsReply(arg.gamePath, '', await fn(arg));
  } catch (err) {
    return modsReply(arg?.gamePath, err.message);
  }
};
/** Active (installe chez l'émulateur) ou désactive un mod en dossier. */
function setFolderMod({ gamePath, system }, m, enabled) {
  if (!enabled) {
    modFolders.uninstall(m.installed);
    return mods.setInstalled(gamePath, m.id, null);
  }
  if (m.installed) return;
  mods.setInstalled(gamePath, m.id, modFolders.install(modEmulator(system), gamePath, m.name, m.file));
}
ipcMain.handle('mods:list', modCall(() => ({})));
ipcMain.handle('mods:add', async (_e, { gamePath, system, files, pick }) => {
  let picked = files;
  if (!picked?.length) {
    const r = await dialog.showOpenDialog(win, pick === 'folder'
      ? { title: 'Choisir le dossier du mod', properties: ['openDirectory'] }
      : { title: 'Choisir un mod', properties: ['openFile', 'multiSelections'],
        filters: [{ name: 'Patchs et archives (IPS, BPS, UPS, ZIP, 7Z, RAR)', extensions: ['ips', 'bps', 'ups', 'zip', '7z', 'rar'] }, { name: 'Tous les fichiers', extensions: ['*'] }] });
    if (r.canceled) return modsReply(gamePath, '', { added: 0 });
    picked = r.filePaths;
  }
  const errors = [];
  let added = 0;
  for (const f of picked) {
    try {
      const isFolder = fs.statSync(f).isDirectory();
      if (isFolder || /\.(zip|7z|rar)$/i.test(f)) {
        const before = new Set(mods.list(gamePath).map((m) => m.id));
        if (await mods.addFolder(gamePath, f, installer.extract) === 'folder') {
          const m = mods.list(gamePath).find((x) => !before.has(x.id));
          try { setFolderMod({ gamePath, system }, mods.get(gamePath, m.id), true); } catch (err) { errors.push(`« ${m.name} » ajouté mais pas activé : ${err.message}`); }
        }
      } else mods.add(gamePath, f);
      added++;
    } catch (err) { errors.push(err.message); }
  }
  return modsReply(gamePath, errors.join('\n'), { added });
});
ipcMain.handle('mods:toggle', modCall((a) => {
  const m = mods.get(a.gamePath, a.id);
  if (m?.kind === 'folder') setFolderMod(a, m, !!a.enabled);
  else mods.setEnabled(a.gamePath, a.id, a.enabled);
}));
ipcMain.handle('mods:remove', modCall((a) => {
  const m = mods.get(a.gamePath, a.id);
  if (m?.installed) modFolders.uninstall(m.installed);
  mods.remove(a.gamePath, a.id);
}));

// Dossier de sauvegarde du jeu, dans l'émulateur qui le lance (lecture seule : rien n'est modifié)
ipcMain.handle('game:openSaveFolder', async (_e, { game, emulatorId }) => {
  const r = registry.resolveForLaunch(game.system, emulatorId, false);
  if (r.error) return { ok: false, error: r.error };
  if (r.choose) return { ok: false, choose: r.choose, systemName: r.systemName };
  const emu = r.emulator;
  const s = savefolder.findSave(emu, game.path);
  if (s.error) return { ok: false, error: s.error, emulator: emu.name };
  if (s.file) shell.showItemInFolder(s.path);
  else {
    const err = await shell.openPath(s.path);
    if (err) return { ok: false, error: err, emulator: emu.name };
  }
  return { ok: true, emulator: emu.name, ...s };
});

// Réglages dans l'émulateur : ajoute le jeu à la liste de l'émulateur qui le lancerait, puis l'ouvre.
// `graphicPacks` (Cemu) : renvoie aussi le dossier des packs graphiques.
// Puis, si l'émulateur le permet (Cemu, Yuzu et forks, Azahar), ouvre directement la fenêtre du jeu dans
// l'émulateur (réglages / profil, ou packs graphiques) comme le ferait un clic droit sur le jeu.
ipcMain.handle('game:openEmulator', async (_e, { game, emulatorId, graphicPacks }) => {
  const r = registry.resolveForLaunch(game.system, emulatorId, false);
  if (r.error) return { ok: false, error: r.error };
  if (r.choose) return { ok: false, choose: r.choose, systemName: r.systemName };
  const emu = r.emulator;
  const list = gamelists.addToGameList(emu, game.path);
  if (list.status === 'running') {
    return { ok: false, error: `${emu.name} est déjà ouvert : ferme-le puis réessaie, pour que « ${game.name} » s'ajoute à sa liste.` };
  }
  // Déjà ouvert (et le jeu déjà dans sa liste) : on s'en sert au lieu d'en lancer un second
  const res = gamelists.isRunning(emu.exe) ? { ok: true, emulator: emu.name } : openEmulator(emu);
  if (!res.ok) return res;
  const what = graphicPacks ? 'graphicPacks' : 'settings';
  if (graphicPacks) res.graphicPacks = gamelists.cemuGraphicPacks(emu);
  if (['added', 'present'].includes(list.status) && gamelists.canOpenInEmulator(emu, what)) {
    res.auto = await gamelists.openInEmulator(emu, game.path, what);
  }
  return { ...res, list };
});

// ---------- Export / import des sauvegardes ----------
const savesCtx = () => ({ games: scanLibrary(config.romFolders).games, emulators: config.emulators, defaults: config.defaults });
ipcMain.handle('saves:export', async () => {
  try {
    const found = saves.collectSaves(savesCtx());
    if (!found.items.length) return { ok: false, error: "Aucune sauvegarde trouvée pour les jeux de ta bibliothèque." };
    const r = await dialog.showSaveDialog(win, {
      title: 'Où enregistrer les sauvegardes ?',
      defaultPath: path.join(app.getPath('documents'), `Sauvegardes-${new Date().toISOString().slice(0, 10)}.zip`),
      filters: [{ name: 'Archive zip', extensions: ['zip'] }],
    });
    if (r.canceled || !r.filePath) return { ok: false, canceled: true };
    saves.writeExport(found.items, r.filePath);
    return { ok: true, file: r.filePath, files: found.items.length, games: found.games, consoles: found.consoles };
  } catch (err) {
    return { ok: false, error: err.message };
  }
});
ipcMain.handle('saves:import', async () => {
  const r = await dialog.showOpenDialog(win, {
    title: "Choisir un export de sauvegardes (.zip) ou des sauvegardes seules",
    properties: ['openFile', 'multiSelections'],
    filters: [{ name: 'Sauvegardes', extensions: ['zip', 'srm', 'sav', 'dsv', 'eep', 'fla', 'mpk', 'sra', 'rtc', 'mcr', 'nv', 'state', 'state1', 'state2', 'state3', 'auto'] }, { name: 'Tous', extensions: ['*'] }],
  });
  if (r.canceled) return { ok: false, canceled: true };
  try {
    return { ok: true, ...saves.importSaves(r.filePaths, savesCtx()) };
  } catch (err) {
    return { ok: false, error: err.message };
  }
});

// ---------- Fichiers complémentaires (BIOS, clés) ----------
// L'interface ne fournit jamais de destination : on ré-analyse le dossier au moment de copier.
// ---------- Import des réglages / sauvegardes d'un autre émulateur ----------
// L'interface ne donne que l'id de l'émulateur cible et le dossier source : les chemins sont recalculés ici.
const emuById = (id) => config.emulators.find((e) => e.id === id);
ipcMain.handle('userdata:plan', (_e, { targetId, sourceDir }) => {
  const t = emuById(targetId);
  return t ? userdata.planImport(t, sourceDir) : { ok: false, error: 'Émulateur introuvable.' };
});
ipcMain.handle('userdata:apply', (_e, { targetId, sourceDir, ids, replaceIds }) => {
  const t = emuById(targetId);
  return t ? userdata.applyImport(t, sourceDir, { ids, replaceIds }) : { ok: false, error: 'Émulateur introuvable.' };
});
ipcMain.handle('userdata:can', (_e, ids) => Object.fromEntries(ids.map((id) => [id, userdata.canImport(emuById(id))])));

// Fichiers requis manquants, par id d'émulateur (pour les onglets de réglages)
ipcMain.handle('extras:missing', (_e, ids) => Object.fromEntries(ids.map((id) => [id, extras.missingDependencies(config.emulators.find((e) => e.id === id))])));
ipcMain.handle('extras:scan', (_e, folder) => {
  if (!folder || !fs.existsSync(folder)) return { ok: false, error: 'Dossier introuvable.' };
  return { ok: true, items: extras.planExtras(folder, config.emulators) };
});
ipcMain.handle('extras:apply', (_e, folder) => {
  if (!folder || !fs.existsSync(folder)) return { ok: false, error: 'Dossier introuvable.' };
  return { ok: true, ...extras.applyExtras(extras.planExtras(folder, config.emulators)) };
});

// ---------- Déchiffreur Azahar (ROMs 3DS) ----------
function azaharKeysPath() {
  if (config.azaharKeys && fs.existsSync(config.azaharKeys)) return config.azaharKeys;
  return decrypt3ds.findKeysFile([config.installed?.azahar?.dir]);
}

ipcMain.handle('decrypt:info', () => ({ keys: azaharKeysPath(), folders: config.romFolders }));

ipcMain.handle('dialog:rom3ds', async () => {
  const r = await dialog.showOpenDialog(win, {
    title: 'Choisir la ROM 3DS à déchiffrer',
    properties: ['openFile'],
    filters: [{ name: 'ROM 3DS', extensions: ['3ds', 'cci', 'cxi'] }, { name: 'Tous', extensions: ['*'] }],
  });
  return r.canceled ? null : r.filePaths[0];
});

ipcMain.handle('dialog:keys', async () => {
  const r = await dialog.showOpenDialog(win, {
    title: 'Choisir ton fichier aes_keys.txt',
    properties: ['openFile'],
    filters: [{ name: 'aes_keys.txt', extensions: ['txt'] }, { name: 'Tous', extensions: ['*'] }],
  });
  if (r.canceled) return null;
  config.azaharKeys = r.filePaths[0];
  saveConfig();
  return config.azaharKeys;
});

let decrypting = false;
ipcMain.handle('decrypt:run', async (e, { input, folder }) => {
  if (decrypting) return { ok: false, error: 'Un déchiffrement est déjà en cours.' };
  if (!input || !fs.existsSync(input)) return { ok: false, error: `ROM introuvable : ${input}` };
  if (!folder || !fs.existsSync(folder)) return { ok: false, error: 'Dossier de ROMs introuvable. Ajoute-en un dans les réglages.' };
  const keysPath = azaharKeysPath();
  if (!keysPath) return { ok: false, error: "Fichier de clés introuvable : choisis ton aes_keys.txt (celui d'Azahar, dans son dossier sysdata)." };
  const output = decrypt3ds.freeOutputPath(folder, input);
  if (path.resolve(output).toLowerCase() === path.resolve(input).toLowerCase()) return { ok: false, error: 'Le fichier de sortie serait identique à la ROM source.' };
  decrypting = true;
  const part = `${output}.part`;
  try {
    const { alreadyClear } = await decrypt3ds.decryptRom({
      input, output: part, keysPath,
      onProgress: (p) => !e.sender.isDestroyed() && e.sender.send('decrypt:progress', p),
    });
    fs.renameSync(part, output);
    return { ok: true, output, alreadyClear };
  } catch (err) {
    fs.rmSync(part, { force: true });
    return { ok: false, error: err.message };
  } finally {
    decrypting = false;
  }
});

ipcMain.handle('emulators:new', () => ({ emulator: registry.addBlank(), config }));

/**
 * Lance un jeu. Le registre choisit l'émulateur ; si plusieurs conviennent et qu'aucun
 * n'est défini par défaut, renvoie la liste pour que l'interface demande.
 */
ipcMain.handle('game:launch', async (_e, { game, emulatorId, remember }) => {
  if (!fs.existsSync(game.path)) return { ok: false, error: `ROM introuvable : ${game.path}` };
  const r = registry.resolveForLaunch(game.system, emulatorId, remember);
  if (r.error) return { ok: false, error: r.error };
  if (r.choose) return { ok: false, choose: r.choose, systemName: r.systemName };
  raConnect.sync(r.emulator); // compte RetroAchievements (émulateur ouvert pour la première fois depuis, etc.)
  try {
    let rom;
    try {
      rom = mods.resolve(game.path); // ROM d'origine, ou sa copie moddée
    } catch (err) {
      return { ok: false, error: err.message };
    }
    await launch(r.emulator, rom, (ms) => {
      registry.addPlaytime(game.path, ms);
      if (win && !win.isDestroyed()) win.webContents.send('game:exited', { path: game.path, stats: config.stats[game.path] });
    });
  } catch (err) {
    return { ok: false, error: err.message };
  }
  registry.recordPlay(game.path);
  return { ok: true, emulator: r.emulator.name, config };
});

// Une seule fenêtre du launcher à la fois : relancer l'app ramène la fenêtre existante
if (!app.requestSingleInstanceLock()) {
  app.quit();
} else {
  app.on('second-instance', () => {
    if (!win) return;
    if (win.isMinimized()) win.restore();
    win.focus();
  });
  app.whenReady().then(async () => {
    // Nettoie les téléchargements interrompus d'une session précédente
    fs.rmSync(path.join(config.installRoot, '_telechargements'), { recursive: true, force: true });
    await primeToken(config.raLogin?.token);
    createWindow();
    // Émulateurs ouverts une première fois depuis la dernière fois : on les connecte au compte RetroAchievements
    setTimeout(() => raConnect.syncAll(), 2000);
  });
}
app.on('before-quit', () => { store.flush(); identifier.flush(); coversChild?.kill(); });
app.on('window-all-closed', () => app.quit());

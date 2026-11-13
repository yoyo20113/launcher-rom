const { app, BrowserWindow, ipcMain, dialog } = require('electron');
const fs = require('fs');
const path = require('path');
const { SYSTEMS, byId } = require('./lib/systems');
const { scanLibrary } = require('./lib/scanner');
const { detectEmulators, launch, newId, PRESETS } = require('./lib/emulators');
const installer = require('./lib/installer');
const decrypt3ds = require('./lib/decrypt3ds');

const CONFIG_PATH = path.join(app.getPath('userData'), 'config.json');
const DEFAULT_CONFIG = {
  romFolders: [],
  emulators: [],
  defaults: {},
  stats: {},
  installed: {}, // id du catalogue -> { version, dir, date }
  installRoot: path.join(app.getPath('userData'), 'emulateurs'),
};

function loadConfig() {
  try {
    return { ...DEFAULT_CONFIG, ...JSON.parse(fs.readFileSync(CONFIG_PATH, 'utf8')) };
  } catch {
    return structuredClone(DEFAULT_CONFIG);
  }
}

let config = loadConfig();

function saveConfig() {
  fs.mkdirSync(path.dirname(CONFIG_PATH), { recursive: true });
  fs.writeFileSync(CONFIG_PATH, JSON.stringify(config, null, 2), 'utf8');
}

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

ipcMain.handle('config:save', (_e, partial) => {
  config = { ...config, ...partial };
  saveConfig();
  return config;
});

ipcMain.handle('library:scan', () => scanLibrary(config.romFolders));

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
  const found = detectEmulators(folder);
  const known = new Set(config.emulators.map((e) => `${e.exe.toLowerCase()}|${e.args}`));
  const added = found.filter((e) => !known.has(`${e.exe.toLowerCase()}|${e.args}`));
  config.emulators.push(...added);
  saveConfig();
  return { added, config };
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
    const known = new Set(config.emulators.map((x) => `${x.exe.toLowerCase()}|${x.args}`));
    const added = emulators.filter((x) => !known.has(`${x.exe.toLowerCase()}|${x.args}`));
    config.emulators.push(...added);
    config.installed = { ...config.installed, [id]: { version, build, dir, date: Date.now() } };
    saveConfig();
    return { ok: true, version, added, config };
  } catch (err) {
    send({ phase: 'Erreur', pct: null });
    return { ok: false, error: err.message };
  } finally {
    installing.delete(id);
  }
});

ipcMain.handle('emulators:open', (_e, id) => {
  const emu = config.emulators.find((x) => x.id === id);
  if (!emu || !emu.exe || !fs.existsSync(emu.exe)) return { ok: false, error: 'Exécutable introuvable.' };
  try {
    const child = require('child_process').spawn(emu.exe, [], { cwd: path.dirname(emu.exe), detached: true, stdio: 'ignore' });
    child.once('error', () => {});
    child.unref();
    return { ok: true };
  } catch (err) {
    return { ok: false, error: err.message };
  }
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

ipcMain.handle('emulators:new', () => ({ id: newId(), name: 'Nouvel émulateur', exe: '', args: '"{rom}"', systems: [] }));

/**
 * Lance un jeu. Si plusieurs émulateurs gèrent la console et qu'aucun n'est
 * défini par défaut, renvoie la liste pour que l'interface demande.
 */
ipcMain.handle('game:launch', async (_e, { game, emulatorId, remember }) => {
  const candidates = config.emulators.filter((e) => e.systems.includes(game.system));
  const systemName = byId[game.system]?.name || game.system;
  if (!fs.existsSync(game.path)) return { ok: false, error: `ROM introuvable : ${game.path}` };
  if (candidates.length === 0) return { ok: false, error: `Aucun émulateur configuré pour ${systemName}. Ajoute-en un dans les réglages.` };

  let emu = candidates.find((e) => e.id === emulatorId) || candidates.find((e) => e.id === config.defaults[game.system]);
  if (!emu && candidates.length === 1) emu = candidates[0];
  if (!emu) return { ok: false, choose: candidates.map(({ id, name }) => ({ id, name })), systemName };

  if (remember) config.defaults[game.system] = emu.id;
  try {
    await launch(emu, game.path);
  } catch (err) {
    return { ok: false, error: err.message };
  }
  const s = config.stats[game.path] || { plays: 0 };
  config.stats[game.path] = { plays: s.plays + 1, last: Date.now() };
  saveConfig();
  return { ok: true, emulator: emu.name, config };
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
  app.whenReady().then(() => {
    // Nettoie les téléchargements interrompus d'une session précédente
    fs.rmSync(path.join(config.installRoot, '_telechargements'), { recursive: true, force: true });
    createWindow();
  });
}
app.on('window-all-closed', () => app.quit());

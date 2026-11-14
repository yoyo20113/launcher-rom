// Ajoute un jeu à la liste de jeux d'un émulateur (dans son propre fichier de réglages), pour que
// ses réglages par jeu (clic droit -> Propriétés, profil de jeu...) soient accessibles.
//
// On ne crée jamais un fichier de réglages : s'il n'existe pas, l'émulateur n'a jamais été ouvert et
// c'est lui qui doit le créer (premier lancement, assistant de configuration). On n'ajoute qu'une ligne,
// et l'ancien fichier est gardé à côté en « .bak-launcher ».
const fs = require('fs');
const os = require('os');
const path = require('path');
const { execFile, execFileSync } = require('child_process');
const { profileForExe } = require('./profiles');

const appdata = () => process.env.APPDATA || path.join(os.homedir(), 'AppData', 'Roaming');
const localappdata = () => process.env.LOCALAPPDATA || path.join(os.homedir(), 'AppData', 'Local');
const docs = () => path.join(os.homedir(), 'Documents');
const fwd = (p) => p.replace(/\\/g, '/');
const norm = (p) => fwd(path.resolve(p)).replace(/\/+$/, '').toLowerCase();
const samePath = (a, b) => !!a && !!b && norm(a) === norm(b);
const has = (dir, name) => fs.existsSync(path.join(dir, name));
const inside = (file, dir) => !!dir && norm(file).startsWith(norm(dir) + '/');

// ---------- INI ligne à ligne (on garde tout le reste du fichier tel quel) ----------
const splitLines = (text) => ({ eol: text.includes('\r\n') ? '\r\n' : '\n', lines: text.split(/\r?\n/) });
const sectionOf = (lines, name) => {
  const start = lines.findIndex((l) => l.trim().toLowerCase() === `[${name.toLowerCase()}]`);
  if (start < 0) return null;
  let end = lines.findIndex((l, i) => i > start && /^\s*\[.*\]\s*$/.test(l));
  if (end < 0) end = lines.length;
  while (end - 1 > start && !lines[end - 1].trim()) end--; // pas après les lignes vides de fin
  return { start, end };
};
const keyRe = (key) => new RegExp(`^\\s*${key.replace(/[\\.]/g, '\\$&')}\\s*=\\s*(.*?)\\s*$`, 'i');
const valuesOf = (lines, sec, key) => {
  const re = keyRe(key);
  return lines.slice(sec.start + 1, sec.end).map((l) => l.match(re)?.[1]).filter((v) => v != null);
};
/** Ajoute `newLines` à la fin de la section (créée si absente). */
const appendToSection = (lines, name, newLines) => {
  const sec = sectionOf(lines, name);
  if (sec) lines.splice(sec.end, 0, ...newLines);
  else {
    while (lines.length && !lines[lines.length - 1].trim()) lines.pop();
    lines.push(`[${name}]`, ...newLines, '');
  }
};

// ---------- Une fonction par format : (texte, jeu) -> nouveau texte, ou null si le jeu y est déjà ----------

// Dolphin : [General] ISOPaths = N, ISOPath0 = dossier...
function dolphin(text, { dir }) {
  const { eol, lines } = splitLines(text);
  const sec = sectionOf(lines, 'General');
  const paths = [];
  let recursive = false;
  if (sec) {
    for (let i = sec.start + 1; i < sec.end; i++) {
      const m = lines[i].match(/^\s*ISOPath(\d+)\s*=\s*(.*?)\s*$/i);
      if (m) paths.push(m[2]);
      if (/^\s*RecursiveISOPaths\s*=\s*true\s*$/i.test(lines[i])) recursive = true;
    }
  }
  if (paths.some((p) => samePath(p, dir) || (recursive && inside(dir, p)))) return null;
  const n = paths.length;
  if (sec) {
    const countAt = lines.findIndex((l, i) => i > sec.start && i < sec.end && /^\s*ISOPaths\s*=/i.test(l));
    if (countAt >= 0) lines.splice(countAt, 1);
  }
  appendToSection(lines, 'General', [`ISOPaths = ${n + 1}`, `ISOPath${n} = ${fwd(dir)}`]);
  return lines.join(eol);
}

// PCSX2 et DuckStation : [GameList] Paths = dossier (une ligne par dossier), RecursivePaths = dossier
function gameListPaths(text, { dir }) {
  const { eol, lines } = splitLines(text);
  const sec = sectionOf(lines, 'GameList');
  if (sec) {
    const plain = valuesOf(lines, sec, 'Paths');
    const recursive = valuesOf(lines, sec, 'RecursivePaths');
    if (plain.some((p) => samePath(p, dir)) || recursive.some((p) => samePath(p, dir) || inside(dir, p))) return null;
  }
  appendToSection(lines, 'GameList', [`Paths = ${dir}`]);
  return lines.join(eol);
}

// PPSSPP : pas de dossiers de jeux, mais une liste « Récents » ([Recent] FileName0 = jeu, ...) affichée à l'accueil
function ppsspp(text, { rom }) {
  const { eol, lines } = splitLines(text);
  const sec = sectionOf(lines, 'Recent');
  const files = [];
  if (sec) {
    for (let i = sec.end - 1; i > sec.start; i--) {
      const m = lines[i].match(/^\s*FileName(\d+)\s*=\s*(.*?)\s*$/i);
      if (m) { files[Number(m[1])] = m[2]; lines.splice(i, 1); }
    }
  }
  const list = files.filter(Boolean);
  if (list.some((f) => samePath(f, rom))) return null;
  appendToSection(lines, 'Recent', [fwd(rom), ...list].map((f, i) => `FileName${i} = ${f}`));
  return lines.join(eol);
}

// Cemu : <GamePaths><Entry>dossier</Entry></GamePaths> dans settings.xml (dossiers parcourus en profondeur)
const xmlEsc = (s) => s.replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;');
const xmlUnesc = (s) => s.replace(/&lt;/g, '<').replace(/&gt;/g, '>').replace(/&amp;/g, '&');
function cemu(text, { dir }) {
  const eol = text.includes('\r\n') ? '\r\n' : '\n';
  const block = text.match(/([ \t]*)<GamePaths\s*\/>|([ \t]*)<GamePaths>([\s\S]*?)<\/GamePaths>/);
  const entries = block?.[3] ? [...block[3].matchAll(/<Entry>([\s\S]*?)<\/Entry>/g)].map((m) => xmlUnesc(m[1].trim())) : [];
  if (entries.some((e) => samePath(e, dir) || inside(dir, e))) return null;
  const indent = block ? (block[1] ?? block[2]) : '    ';
  const all = [...entries, fwd(dir)].map((e) => `${indent}    <Entry>${xmlEsc(e)}</Entry>`);
  const xml = `${indent}<GamePaths>${eol}${all.join(eol)}${eol}${indent}</GamePaths>`;
  if (block) return text.replace(block[0], xml);
  if (!/<\/content>/.test(text)) throw new Error('settings.xml de Cemu non reconnu.');
  return text.replace(/<\/content>/, `${xml}${eol}</content>`);
}

// Azahar / Citra / Yuzu et forks (Qt) : [UI] Paths\gamedirs\size=N, Paths\gamedirs\1\path=dossier...
function qtGameDirs(text, { dir }) {
  const { eol, lines } = splitLines(text);
  const sec = sectionOf(lines, 'UI');
  if (!sec) throw new Error('section [UI] introuvable.');
  const sizeAt = lines.findIndex((l, i) => i > sec.start && i < sec.end && /^\s*Paths\\gamedirs\\size\s*=/i.test(l));
  let last = sizeAt;
  const dirs = [];
  for (let i = sec.start + 1; i < sec.end; i++) {
    const m = lines[i].match(/^\s*Paths\\gamedirs\\(\d+)\\(path|deep_scan)\s*=\s*(.*?)\s*$/i);
    if (!m) continue;
    last = i;
    dirs[m[1]] ||= {};
    dirs[m[1]][m[2].toLowerCase()] = m[3];
  }
  const known = dirs.filter(Boolean);
  if (known.some((d) => samePath(d.path, dir) || (/true/i.test(d.deep_scan) && inside(dir, d.path)))) return null;
  const n = Math.max(known.length, sizeAt >= 0 ? Number(lines[sizeAt].split('=')[1]) || 0 : 0) + 1;
  const k = `Paths\\gamedirs\\${n}`;
  const entry = [`${k}\\path=${fwd(dir)}`, `${k}\\deep_scan\\default=true`, `${k}\\deep_scan=false`, `${k}\\expanded\\default=true`, `${k}\\expanded=true`];
  lines.splice((last >= 0 ? last : sec.end - 1) + 1, 0, ...entry);
  const sizeLine = `Paths\\gamedirs\\size=${n}`;
  if (sizeAt >= 0) lines[sizeAt] = sizeLine;
  else lines.splice(sec.start + 1, 0, sizeLine);
  return lines.join(eol);
}

// Ryujinx : "game_dirs": [ ... ] dans Config.json
function ryujinx(text, { dir }) {
  const cfg = JSON.parse(text);
  const dirs = Array.isArray(cfg.game_dirs) ? cfg.game_dirs : [];
  if (dirs.some((d) => samePath(d, dir))) return null;
  cfg.game_dirs = [...dirs, dir];
  return JSON.stringify(cfg, null, 2);
}

// Flycast : [config] Dreamcast.ContentPath = dossier1;dossier2
function flycast(text, { dir }) {
  const { eol, lines } = splitLines(text);
  const sec = sectionOf(lines, 'config');
  const at = sec ? lines.findIndex((l, i) => i > sec.start && i < sec.end && keyRe('Dreamcast.ContentPath').test(l)) : -1;
  const list = at >= 0 ? lines[at].match(keyRe('Dreamcast.ContentPath'))[1].split(';').filter(Boolean) : [];
  if (list.some((p) => samePath(p, dir) || inside(dir, p))) return null;
  const line = `Dreamcast.ContentPath = ${[...list, dir].join(';')}`;
  if (at >= 0) lines[at] = line; else appendToSection(lines, 'config', [line]);
  return lines.join(eol);
}

// ---------- Émulateurs : où est le fichier, quel format, où trouver les réglages du jeu ----------
// auto : l'émulateur sait être piloté par uiauto.ps1 (kind) ; regex des entrées de son menu clic droit.
const QT_AUTO = { kind: 'qt', settings: '^(Properties|Propri[ée]t[ée]s)$' };
const SPECS = {
  Dolphin: { edit: dolphin, hint: 'clic droit sur le jeu → Propriétés', portable: (d) => has(d, 'portable.txt'),
    files: (d) => [path.join(d, 'User', 'Config', 'Dolphin.ini'), path.join(appdata(), 'Dolphin Emulator', 'Config', 'Dolphin.ini'), path.join(docs(), 'Dolphin Emulator', 'Config', 'Dolphin.ini')] },
  PCSX2: { edit: gameListPaths, hint: 'clic droit sur le jeu → Propriétés', portable: (d) => has(d, 'portable.ini') || has(d, 'portable.txt'),
    files: (d) => [path.join(d, 'inis', 'PCSX2.ini'), path.join(docs(), 'PCSX2', 'inis', 'PCSX2.ini')] },
  DuckStation: { edit: gameListPaths, hint: 'clic droit sur le jeu → Propriétés', portable: (d) => has(d, 'portable.txt') || has(d, 'settings.ini'),
    files: (d) => [path.join(d, 'settings.ini'), path.join(docs(), 'DuckStation', 'settings.ini'), path.join(localappdata(), 'DuckStation', 'settings.ini')] },
  PPSSPP: { edit: ppsspp, hint: "onglet « Récents » : clique sur le jeu → Créer une config de jeu", portable: (d) => !has(d, 'installed.txt'),
    files: (d) => [path.join(d, 'memstick', 'PSP', 'SYSTEM', 'ppsspp.ini'), path.join(docs(), 'PPSSPP', 'PSP', 'SYSTEM', 'ppsspp.ini')] },
  Cemu: { edit: cemu, hint: 'clic droit sur le jeu → Edit game profile', portable: (d) => has(d, 'portable'),
    auto: { kind: 'cemu', settings: 'game profile|profil', graphicPacks: 'graphic|graphique' },
    files: (d) => [path.join(d, 'portable', 'settings.xml'), path.join(d, 'settings.xml'), path.join(appdata(), 'Cemu', 'settings.xml')] },
  'Azahar / Citra': { edit: qtGameDirs, hint: 'clic droit sur le jeu → Propriétés', portable: (d) => has(d, 'user'), auto: QT_AUTO,
    files: (d) => [path.join(d, 'user', 'config', 'qt-config.ini'), ...['Azahar', 'Citra', 'Lime3DS'].map((n) => path.join(appdata(), n, 'config', 'qt-config.ini'))] },
  'Yuzu (fork)': { edit: qtGameDirs, hint: 'clic droit sur le jeu → Propriétés', portable: (d) => has(d, 'user'), auto: QT_AUTO,
    files: (d, exe) => [path.join(d, 'user', 'config', 'qt-config.ini'), path.join(appdata(), path.basename(exe, '.exe'), 'config', 'qt-config.ini')] },
  Ryujinx: { edit: ryujinx, hint: 'clic droit sur le jeu', portable: (d) => has(d, 'portable'),
    files: (d) => [path.join(d, 'portable', 'Config.json'), path.join(appdata(), 'Ryujinx', 'Config.json')] },
  Flycast: { edit: flycast, hint: 'le jeu est dans sa liste',
    files: (d) => [path.join(d, 'emu.cfg'), path.join(appdata(), 'flycast', 'emu.cfg')] },
};

/** Dossier à ajouter pour ce jeu. Jeu Wii U en dossier (…/Jeu/code/jeu.rpx) : le dossier qui contient « Jeu ». */
function gameDir(rom) {
  const dir = path.dirname(rom);
  if (path.extname(rom).toLowerCase() === '.rpx' && path.basename(dir).toLowerCase() === 'code') return path.dirname(path.dirname(dir));
  return dir;
}

const specOf = (emu) => SPECS[profileForExe(emu?.exe)?.name];
/**
 * Fichier de réglages actuel de l'émulateur (null s'il n'a jamais été ouvert).
 * Émulateur portable (cas des installations du launcher) : uniquement le sien, jamais celui d'une autre installation.
 */
function settingsFile(emu) {
  const spec = specOf(emu);
  if (!spec) return null;
  const d = path.dirname(emu.exe);
  const files = spec.files(d, emu.exe);
  return (spec.portable?.(d) ? files.slice(0, 1) : files).find((f) => fs.existsSync(f)) || null;
}

/** L'émulateur tourne-t-il ? (il réécrirait ses réglages en quittant et ne verrait pas le jeu) */
function isRunning(exe) {
  try {
    const out = execFileSync('tasklist', ['/FI', `IMAGENAME eq ${path.basename(exe)}`, '/NH', '/FO', 'CSV'], { encoding: 'utf8', windowsHide: true });
    return out.toLowerCase().includes(`"${path.basename(exe).toLowerCase()}"`);
  } catch {
    return false;
  }
}

/**
 * Ajoute le jeu à la liste de l'émulateur.
 * -> { status: 'added' | 'present' | 'running' | 'noconfig' | 'unsupported' | 'error', hint?, file?, error? }
 */
function addToGameList(emu, rom, { running = isRunning } = {}) {
  const spec = specOf(emu);
  if (!spec) return { status: 'unsupported' };
  const file = settingsFile(emu);
  if (!file) return { status: 'noconfig', hint: spec.hint };
  try {
    const text = fs.readFileSync(file, 'utf8');
    const next = spec.edit(text, { rom, dir: gameDir(rom) });
    if (next == null) return { status: 'present', hint: spec.hint, file };
    if (running(emu.exe)) return { status: 'running', hint: spec.hint, file };
    fs.copyFileSync(file, `${file}.bak-launcher`);
    fs.writeFileSync(`${file}.tmp-launcher`, next, 'utf8');
    fs.renameSync(`${file}.tmp-launcher`, file);
    return { status: 'added', hint: spec.hint, file };
  } catch (err) {
    return { status: 'error', error: err.message, hint: spec.hint, file };
  }
}

/** Dossier des packs graphiques de Cemu (à côté de son settings.xml), et s'il en contient. */
function cemuGraphicPacks(emu) {
  const file = settingsFile(emu);
  const dir = path.join(file ? path.dirname(file) : path.dirname(emu.exe), 'graphicPacks');
  let count = 0;
  try { count = fs.readdirSync(dir).length; } catch { /* pas encore de dossier */ }
  return { dir, installed: count > 0 };
}

/** Peut-on ouvrir directement cette fenêtre du jeu (`settings` ou `graphicPacks`) dans cet émulateur ? */
const canOpenInEmulator = (emu, what = 'settings') => !!specOf(emu)?.auto?.[what];

/**
 * Ouvre la fenêtre de réglages du jeu dans l'émulateur (déjà lancé ou en train de se lancer) : trouve le jeu
 * dans sa liste et choisit l'entrée de son menu clic droit. Uniquement par messages aux fenêtres de
 * l'émulateur (la souris ne bouge pas). -> Promise<{ ok, step, error? }>
 */
function openInEmulator(emu, rom, what = 'settings', { timeoutSec = 45 } = {}) {
  const auto = specOf(emu)?.auto;
  if (!auto?.[what]) return Promise.resolve({ ok: false, step: 'unsupported' });
  const script = path.join(__dirname, 'uiauto.ps1').replace(/app\.asar([\\/])/, 'app.asar.unpacked$1');
  const args = ['-NoProfile', '-NonInteractive', '-ExecutionPolicy', 'Bypass', '-File', script,
    '-Exe', emu.exe, '-Kind', auto.kind, '-Rom', rom, '-Menu', auto[what], '-TimeoutSec', String(timeoutSec)];
  if (auto.kind === 'cemu') {
    const file = settingsFile(emu);
    args.push('-CachePath', path.join(file ? path.dirname(file) : path.dirname(emu.exe), 'title_list_cache.xml'));
  }
  return new Promise((resolve) => {
    execFile('powershell.exe', args, { windowsHide: true, timeout: (timeoutSec + 15) * 1000, encoding: 'utf8' }, (err, stdout) => {
      const line = String(stdout || '').trim().split(/\r?\n/).pop();
      try { return resolve(JSON.parse(line)); } catch { /* pas de JSON : erreur ci-dessous */ }
      resolve({ ok: false, step: 'script', error: err?.message || 'réponse inattendue' });
    });
  });
}

module.exports = { addToGameList, cemuGraphicPacks, canOpenInEmulator, openInEmulator, isRunning, gameDir, settingsFile, SPECS, ini: { splitLines, sectionOf, keyRe, appendToSection }, samePath, fwd, edits: { dolphin, gameListPaths, ppsspp, cemu, qtGameDirs, ryujinx, flycast } };

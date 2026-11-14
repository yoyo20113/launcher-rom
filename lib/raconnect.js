// Connexion du compte RetroAchievements dans les émulateurs installés.
//
// On se connecte une fois avec le pseudo et le mot de passe : RetroAchievements renvoie un jeton de
// connexion, celui que chaque émulateur garde après s'être connecté lui-même. Le mot de passe n'est
// jamais enregistré ; le jeton est gardé chiffré par Windows (protect.encrypt / protect.decrypt).
//
// Le jeton est ensuite écrit dans le fichier de réglages de chaque émulateur compatible, au format de
// cet émulateur (vérifié dans leur code source). Comme pour la liste de jeux : on ne crée jamais le
// fichier principal d'un émulateur jamais ouvert (il sera connecté plus tard, voir syncAll), on n'écrit
// pas pendant qu'il tourne, et l'ancien fichier est gardé en « .bak-launcher ».
const fs = require('fs');
const os = require('os');
const path = require('path');
const crypto = require('crypto');
const { execFileSync } = require('child_process');
const { profileForExe } = require('./profiles');
const gamelists = require('./gamelists');

const { splitLines, sectionOf, keyRe, appendToSection } = gamelists.ini;
const LOGIN_URL = 'https://retroachievements.org/dorequest.php';
const USER_AGENT = 'LauncherROM/1.0';
const appdata = () => process.env.APPDATA || path.join(os.homedir(), 'AppData', 'Roaming');
const unix = () => String(Math.floor(Date.now() / 1000));

// ---------- INI ----------
/** Valeur d'une clé dans une section ('' si absente). */
function iniGet(text, section, key) {
  const { lines } = splitLines(text);
  const sec = sectionOf(lines, section);
  if (!sec) return '';
  for (let i = sec.start + 1; i < sec.end; i++) {
    const m = lines[i].match(keyRe(key));
    if (m) return m[1];
  }
  return '';
}
/** Remplace ou ajoute des clés dans une section (créée si absente). */
function iniSet(text, section, values) {
  const { eol, lines } = splitLines(text);
  const missing = [];
  for (const [key, value] of Object.entries(values)) {
    const sec = sectionOf(lines, section);
    const at = sec ? lines.findIndex((l, i) => i > sec.start && i < sec.end && keyRe(key).test(l)) : -1;
    if (at >= 0) lines[at] = `${key} = ${value}`;
    else missing.push(`${key} = ${value}`);
  }
  if (missing.length) appendToSection(lines, section, missing);
  return lines.join(eol);
}

// RetroArch (retroarch.cfg) : pas de sections, valeurs entre guillemets
const cfgRe = (key) => new RegExp(`^\\s*${key}\\s*=\\s*"?(.*?)"?\\s*$`);
function cfgGet(text, key) {
  return splitLines(text).lines.map((l) => l.match(cfgRe(key))?.[1]).find((v) => v != null) || '';
}
function cfgSet(text, values) {
  const { eol, lines } = splitLines(text);
  for (const [key, value] of Object.entries(values)) {
    const line = `${key} = "${value}"`;
    const at = lines.findIndex((l) => cfgRe(key).test(l));
    if (at >= 0) lines[at] = line;
    else {
      while (lines.length && !lines[lines.length - 1].trim()) lines.pop();
      lines.push(line, '');
    }
  }
  return lines.join(eol);
}

// ---------- DuckStation : jeton chiffré (copie exacte de Achievements::EncryptLoginToken) ----------
// Clé = SHA-256(identifiant de la machine + pseudo) puis 100 tours de SHA-256 ; AES-128-CBC
// (clé = 16 premiers octets, IV = 16 suivants), complété par des zéros, en base64.
// En mode portable (cas des installations du launcher), l'identifiant de la machine n'est pas utilisé.
function machineGuid() {
  try {
    const out = execFileSync('reg', ['query', 'HKLM\\SOFTWARE\\Microsoft\\Cryptography', '/v', 'MachineGuid'], { encoding: 'utf8', windowsHide: true });
    return out.match(/MachineGuid\s+REG_SZ\s+(\S+)/)?.[1] || '';
  } catch {
    return '';
  }
}
function duckstationKey(user, portable, guid = machineGuid) {
  const h = crypto.createHash('sha256');
  const g = portable ? '' : guid();
  if (g) h.update(Buffer.concat([Buffer.from(g, 'latin1'), Buffer.from([0])])); // RegGetValueA compte le zéro final
  h.update(Buffer.from(user, 'utf8'));
  let key = h.digest();
  for (let i = 0; i < 100; i++) key = crypto.createHash('sha256').update(key).digest();
  return key;
}
function duckstationEncrypt(token, user, portable, guid) {
  const key = duckstationKey(user, portable, guid);
  const data = Buffer.alloc(Math.ceil(Buffer.byteLength(token) / 16) * 16);
  data.write(token, 'utf8');
  const c = crypto.createCipheriv('aes-128-cbc', key.subarray(0, 16), key.subarray(16, 32)).setAutoPadding(false);
  return Buffer.concat([c.update(data), c.final()]).toString('base64');
}
function duckstationDecrypt(enc, user, portable, guid) {
  const key = duckstationKey(user, portable, guid);
  const d = crypto.createDecipheriv('aes-128-cbc', key.subarray(0, 16), key.subarray(16, 32)).setAutoPadding(false);
  return Buffer.concat([d.update(Buffer.from(enc, 'base64')), d.final()]).toString('utf8').replace(/\0+$/, '');
}

// ---------- Émulateurs compatibles ----------
// file(emu) : fichier à modifier (null si l'émulateur n'a jamais été ouvert)
// user(text) : pseudo déjà connecté ; hasToken(text, file) : un jeton est-il déjà là ?
// write(text, { user, token, file }) : nouveau texte ; extra(file, account) : fichiers annexes
const SPECS = {
  RetroArch: {
    file: (emu) => [path.join(path.dirname(emu.exe), 'retroarch.cfg'), path.join(appdata(), 'RetroArch', 'retroarch.cfg')].find((f) => fs.existsSync(f)) || null,
    user: (t) => cfgGet(t, 'cheevos_username'),
    hasToken: (t) => !!cfgGet(t, 'cheevos_token'),
    write: (t, a) => cfgSet(t, { cheevos_enable: 'true', cheevos_username: a.user, cheevos_token: a.token, cheevos_password: '' }),
  },
  DuckStation: {
    file: (emu) => gamelists.settingsFile(emu),
    user: (t) => iniGet(t, 'Cheevos', 'Username'),
    hasToken: (t) => !!iniGet(t, 'Cheevos', 'Token'),
    write: (t, a) => iniSet(t, 'Cheevos', {
      Enabled: 'true', Username: a.user,
      Token: duckstationEncrypt(a.token, a.user, a.portable, a.guid), LoginTimestamp: unix(),
    }),
  },
  // PCSX2 déplace lui-même un jeton trouvé dans PCSX2.ini vers son fichier de secrets au démarrage
  PCSX2: {
    file: (emu) => gamelists.settingsFile(emu),
    user: (t) => iniGet(t, 'Achievements', 'Username'),
    hasToken: (t) => !!(iniGet(t, 'Achievements', 'Token') || iniGet(t, 'Achievements', 'LoginTimestamp')),
    write: (t, a) => iniSet(t, 'Achievements', { Enabled: 'true', Username: a.user, Token: a.token, LoginTimestamp: unix() }),
  },
  // Dolphin : fichier à part, RetroAchievements.ini, à côté de Dolphin.ini (créé s'il manque)
  Dolphin: {
    file: (emu) => {
      const main = gamelists.settingsFile(emu);
      return main ? path.join(path.dirname(main), 'RetroAchievements.ini') : null;
    },
    create: true,
    user: (t) => iniGet(t, 'Achievements', 'Username'),
    hasToken: (t) => !!iniGet(t, 'Achievements', 'ApiToken'),
    write: (t, a) => iniSet(t, 'Achievements', { Enabled: 'True', Username: a.user, ApiToken: a.token }),
  },
  // PPSSPP : pseudo dans ppsspp.ini, jeton dans ppsspp_retroachievements.dat à côté
  PPSSPP: {
    file: (emu) => gamelists.settingsFile(emu),
    user: (t) => iniGet(t, 'Achievements', 'AchievementsUserName'),
    hasToken: (_t, file) => { try { return fs.statSync(path.join(path.dirname(file), 'ppsspp_retroachievements.dat')).size > 0; } catch { return false; } },
    write: (t, a) => iniSet(t, 'Achievements', { AchievementsEnable: 'True', AchievementsUserName: a.user }),
    extra: (file, a) => fs.writeFileSync(path.join(path.dirname(file), 'ppsspp_retroachievements.dat'), a.token),
  },
  Flycast: {
    file: (emu) => gamelists.settingsFile(emu),
    user: (t) => iniGet(t, 'achievements', 'UserName'),
    hasToken: (t) => !!iniGet(t, 'achievements', 'Token'),
    write: (t, a) => iniSet(t, 'achievements', { Enabled: 'yes', UserName: a.user, Token: a.token }),
  },
};
const specOf = (emu) => SPECS[profileForExe(emu?.exe)?.name];
const supports = (emu) => !!specOf(emu);

/**
 * Connecte un émulateur au compte.
 * -> { status: 'connected' | 'already' | 'noconfig' | 'running' | 'unsupported' | 'error', error? }
 */
function connectEmulator(emu, account, { running = gamelists.isRunning, guid } = {}) {
  const spec = specOf(emu);
  if (!spec) return { status: 'unsupported' };
  try {
    const file = spec.file(emu);
    const exists = !!file && fs.existsSync(file);
    if (!file || (!exists && !spec.create)) return { status: 'noconfig' };
    const text = exists ? fs.readFileSync(file, 'utf8') : '';
    // Déjà connecté à ce compte (par le launcher ou dans l'émulateur) : on n'y touche pas
    if (exists && spec.user(text).toLowerCase() === account.user.toLowerCase() && spec.hasToken(text, file)) return { status: 'already' };
    if (running(emu.exe)) return { status: 'running' };
    // DuckStation : clé différente en mode portable (réglages à côté de l'exécutable)
    const portable = gamelists.samePath(path.dirname(file), path.dirname(emu.exe));
    const next = spec.write(text, { ...account, portable, guid });
    if (exists) fs.copyFileSync(file, `${file}.bak-launcher`);
    fs.writeFileSync(`${file}.tmp-launcher`, next, 'utf8');
    fs.renameSync(`${file}.tmp-launcher`, file);
    spec.extra?.(file, account);
    return { status: 'connected' };
  } catch (err) {
    return { status: 'error', error: err.message };
  }
}

/**
 * Compte RetroAchievements des émulateurs, rangé dans config.raLogin = { user, token (chiffré) }.
 * protect : { encrypt(str) -> str | Promise<str>, decrypt(str) -> str } (safeStorage d'Electron dans l'appli).
 */
function createRaConnect({ store, protect, fetchImpl = fetch, running, guid }) {
  const account = () => {
    const l = store.data.raLogin;
    if (!l?.user || !l?.token) return null;
    try {
      return { user: l.user, token: protect.decrypt(l.token) };
    } catch {
      return null; // jeton illisible (autre compte Windows...) : il faudra se reconnecter
    }
  };

  /** Connecte chaque émulateur (un seul passage par exécutable : RetroArch a une entrée par cœur). */
  function syncAll(emulators = store.data.emulators || []) {
    const a = account();
    if (!a) return [];
    const seen = new Set();
    const out = [];
    for (const emu of emulators) {
      if (!emu?.exe || !supports(emu) || seen.has(emu.exe.toLowerCase())) continue;
      seen.add(emu.exe.toLowerCase());
      const name = profileForExe(emu.exe).name;
      out.push({ id: emu.id, name, ...connectEmulator(emu, a, { running, guid }) });
    }
    return out;
  }

  return {
    supports,
    syncAll,
    /** Connecte un seul émulateur (avant de lancer un jeu, après un ajout). */
    sync: (emu) => (account() && supports(emu) ? connectEmulator(emu, account(), { running, guid }) : null),

    status: () => ({ user: store.data.raLogin?.user || '', connected: !!account() }),

    /** Pseudo + mot de passe -> jeton (le mot de passe n'est pas gardé), puis connexion des émulateurs. */
    async login(user, password) {
      const u = String(user || '').trim();
      if (!u || !password) return { ok: false, error: 'Pseudo et mot de passe requis.' };
      let res;
      try {
        res = await fetchImpl(LOGIN_URL, {
          method: 'POST',
          headers: { 'Content-Type': 'application/x-www-form-urlencoded', 'User-Agent': USER_AGENT },
          body: new URLSearchParams({ r: 'login2', u, p: password }).toString(),
        });
      } catch (err) {
        return { ok: false, error: `RetroAchievements injoignable : ${err.message}` };
      }
      let j = null;
      try { j = await res.json(); } catch { /* réponse non JSON */ }
      if (!j?.Success || !j.Token) {
        const refused = res.status === 401 || /invalid user\/password/i.test(j?.Error || '');
        return { ok: false, error: refused ? 'Pseudo ou mot de passe incorrect.' : j?.Error || `RetroAchievements a répondu ${res.status}.` };
      }
      const name = j.User || u;
      store.update({ raLogin: { user: name, token: await protect.encrypt(j.Token) } });
      return { ok: true, user: name, emulators: syncAll() };
    },

    /** Oublie le compte dans le launcher (les émulateurs gardent leur propre connexion). */
    logout() {
      store.update({ raLogin: {} });
    },
  };
}

module.exports = { createRaConnect, connectEmulator, duckstationEncrypt, duckstationDecrypt, SPECS };

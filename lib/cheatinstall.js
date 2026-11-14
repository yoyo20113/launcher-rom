// « Utiliser dans l'émulateur » : ajoute un code de triche dans les fichiers de triches de l'émulateur
// et y active les triches, pour qu'il s'applique tout seul au prochain lancement du jeu.
//
//  - melonDS   : <ROM>.mch (à côté de la ROM, ou dans CheatFilePath), rubrique « Launcher ROM ».
//                Codes Action Replay « XXXXXXXX YYYYYYYY ». Triches activées : EnableCheats = true.
//  - RetroArch : <cheat_database_path>/<nom du cœur>/<ROM>.cht, chargé tout seul au lancement du jeu.
//                Triches appliquées au lancement : apply_cheats_after_load = "true" (retroarch.cfg).
//
// `single` : l'émulateur n'accepte qu'un code actif à la fois -> les autres sont retirés avant d'ajouter.
// Aucun des deux n'a cette limite aujourd'hui, mais un futur émulateur n'a qu'à le déclarer.
const fs = require('fs');
const os = require('os');
const path = require('path');
const { profileForExe } = require('./profiles');

const appdata = () => process.env.APPDATA || path.join(os.homedir(), 'AppData', 'Roaming');
const localAppdata = () => process.env.LOCALAPPDATA || path.join(os.homedir(), 'AppData', 'Local');
const readText = (f) => { try { return fs.readFileSync(f, 'utf8'); } catch { return null; } };
const romStem = (rom) => path.basename(rom).replace(/\.[^.]+$/, '');
const eol = (text) => (/\r\n/.test(text || '') ? '\r\n' : '\n');

/** Code comparable : chiffres hexa / lettres seulement, en majuscules (« 9201A570+0000D1F8 » = « 9201a570 0000d1f8 »). */
const normCode = (code) => String(code).toUpperCase().replace(/[^0-9A-Z]/g, '');

/** Écrit un fichier sans jamais laisser un fichier à moitié écrit. */
function writeSafe(file, text) {
  fs.mkdirSync(path.dirname(file), { recursive: true });
  fs.writeFileSync(`${file}.tmp`, text, 'utf8');
  fs.renameSync(`${file}.tmp`, file);
}

/** Met `key = value` dans la section `section` d'un fichier ini / toml (ajoutée si absente). */
function setIniKey(text, section, key, value) {
  const nl = eol(text);
  const lines = text ? text.split(/\r?\n/) : [];
  let inSec = !section;
  let secAt = -1;
  for (let i = 0; i < lines.length; i++) {
    const s = lines[i].match(/^\s*\[([^\]]*)\]\s*$/);
    if (s) {
      inSec = section ? s[1].trim() === section : false;
      if (inSec) secAt = i;
      continue;
    }
    if (inSec && new RegExp(`^\\s*${key}\\s*=`).test(lines[i])) {
      lines[i] = `${key}${lines[i].match(/\s*=\s*/)[0]}${value}`;
      return lines.join(nl);
    }
  }
  const line = `${key} = ${value}`;
  if (!section) { // clé hors section : avant la première section
    const first = lines.findIndex((l) => /^\s*\[/.test(l));
    lines.splice(first < 0 ? lines.length : first, 0, line);
  } else if (secAt >= 0) lines.splice(secAt + 1, 0, line);
  else {
    while (lines.length && lines[lines.length - 1] === '') lines.pop();
    lines.push('', `[${section}]`, line, '');
  }
  return lines.join(nl);
}

// ---------- melonDS ----------
/** Fichier .mch : rubriques (en-tête gardé tel quel) et codes. */
function parseMch(text) {
  const cats = [];
  let cat = null;
  let code = null;
  for (const raw of String(text || '').split(/\r?\n/)) {
    const line = raw.trim();
    if (!line) continue;
    if (/^CAT\b/.test(line)) {
      cat = { header: line, name: line.replace(/^CAT\s+(\d+\s+)?/, ''), codes: [] };
      cats.push(cat);
      code = null;
    } else if (/^CODE\b/.test(line)) {
      const m = line.match(/^CODE\s+(\d+)\s*(.*)$/) || [null, '0', line.slice(4).trim()];
      if (!cat) { cat = { header: 'CAT Launcher ROM', name: 'Launcher ROM', codes: [] }; cats.push(cat); }
      code = { enabled: m[1] !== '0', name: m[2], lines: [] };
      cat.codes.push(code);
    } else if (code) code.lines.push(line);
  }
  return cats;
}
function writeMch(cats) {
  let out = '';
  for (const c of cats) {
    out += `${c.header}\r\n\r\n`;
    for (const code of c.codes) out += `CODE ${code.enabled ? 1 : 0} ${code.name}\r\n${code.lines.join('\r\n')}\r\n\r\n`;
  }
  return out;
}
/** « A+B+C+D » -> ["A B", "C D"] ; null si ce n'est pas un code Action Replay DS. */
function arPairs(code) {
  const parts = String(code).split(/[+\s]+/).filter(Boolean);
  if (!parts.length || parts.length % 2 || !parts.every((p) => /^[0-9a-f]{8}$/i.test(p))) return null;
  const out = [];
  for (let i = 0; i < parts.length; i += 2) out.push(`${parts[i].toUpperCase()} ${parts[i + 1].toUpperCase()}`);
  return out;
}

const MELON_CAT = 'Launcher ROM';
const melonDS = {
  single: false,
  config(emu) {
    const d = path.dirname(emu.exe);
    const found = [
      path.join(d, 'melonDS.toml'), path.join(appdata(), 'melonDS', 'melonDS.toml'), path.join(localAppdata(), 'melonDS', 'melonDS.toml'),
      path.join(d, 'melonDS.ini'), path.join(appdata(), 'melonDS', 'melonDS.ini'),
    ].find((f) => fs.existsSync(f));
    // Jamais lancé : réglages créés à côté de l'exécutable (melonDS les y lit en priorité)
    return found || path.join(d, 'melonDS.toml');
  },
  file(emu, rom) {
    const cfg = readText(this.config(emu)) || '';
    let dir = cfg.match(/^\s*CheatFilePath\s*=\s*"?([^"\r\n]*)"?/m)?.[1]?.trim();
    if (dir && /\.toml$/i.test(this.config(emu))) dir = dir.replace(/\\\\/g, '\\'); // chaîne toml : « C:\\Jeux »
    return path.join(dir || path.dirname(rom), `${romStem(rom)}.mch`);
  },
  active(emu, rom) {
    return parseMch(readText(this.file(emu, rom))).flatMap((c) => c.codes).filter((c) => c.enabled).map((c) => normCode(c.lines.join('')));
  },
  canUse: (cheat) => !!arPairs(cheat.code),
  set(emu, rom, cheat, on) {
    const file = this.file(emu, rom);
    const cats = parseMch(readText(file));
    const key = normCode(cheat.code);
    const same = (c) => normCode(c.lines.join('')) === key;
    if (on && this.single) { // un seul code : les nôtres sont supprimés, ceux ajoutés à la main seulement désactivés
      for (const c of cats) if (c.name === MELON_CAT) c.codes = c.codes.filter(same);
      for (const c of cats.flatMap((x) => x.codes)) if (!same(c)) c.enabled = false;
    }
    const mine = cats.flatMap((c) => c.codes).filter(same);
    if (on) {
      if (mine.length) mine.forEach((c) => { c.enabled = true; });
      else {
        let cat = cats.find((c) => c.name === MELON_CAT);
        if (!cat) { cat = { header: `CAT ${MELON_CAT}`, name: MELON_CAT, codes: [] }; cats.push(cat); }
        cat.codes.push({ enabled: true, name: cheat.desc.replace(/[\r\n]+/g, ' ').slice(0, 120), lines: arPairs(cheat.code) });
      }
    } else {
      // Retirer : supprimé de notre rubrique, seulement désactivé ailleurs (codes ajoutés à la main)
      for (const c of cats) c.codes = c.codes.filter((x) => !(same(x) && c.name === MELON_CAT));
      for (const c of cats.flatMap((x) => x.codes)) if (same(c)) c.enabled = false;
    }
    writeSafe(file, writeMch(cats.filter((c) => c.codes.length || c.name !== MELON_CAT)));
    if (on) {
      const cfg = this.config(emu);
      const text = readText(cfg);
      // melonDS 1.x (toml) : réglage de la fenêtre (Instance0), et à la racine pour les versions qui l'y lisent.
      // melonDS 0.9 (ini) : EnableCheats=1.
      writeSafe(cfg, /\.ini$/i.test(cfg) ? setIniKey(text || '', null, 'EnableCheats', '1').replace(/^EnableCheats = 1$/m, 'EnableCheats=1')
        : setIniKey(setIniKey(text || '', null, 'EnableCheats', 'true'), 'Instance0', 'EnableCheats', 'true'));
    }
  },
};

// ---------- RetroArch ----------
/** Fichier .cht de RetroArch -> liste de codes { clé: valeur } (clés sans le préfixe « cheatN_ »). */
function parseChtEntries(text) {
  const kv = {};
  for (const line of String(text || '').split(/\r?\n/)) {
    const m = line.match(/^\s*(\w+)\s*=\s*"?(.*?)"?\s*$/);
    if (m) kv[m[1]] = m[2];
  }
  const out = [];
  for (let i = 0; i < (Number(kv.cheats) || 0); i++) {
    const e = {};
    for (const [k, v] of Object.entries(kv)) {
      const m = k.match(/^cheat(\d+)_(\w+)$/);
      if (m && Number(m[1]) === i) e[m[2]] = v;
    }
    out.push(e);
  }
  return out;
}
function writeChtEntries(entries) {
  let out = `cheats = ${entries.length}\n\n`;
  entries.forEach((e, i) => {
    for (const [k, v] of Object.entries(e)) out += `cheat${i}_${k} = "${String(v).replace(/"/g, "'")}"\n`;
    out += '\n';
  });
  return out;
}

const retroArch = {
  single: false,
  dirs(emu) {
    const d = path.dirname(emu.exe);
    const cfgFile = [path.join(d, 'retroarch.cfg'), path.join(appdata(), 'RetroArch', 'retroarch.cfg')].find((f) => fs.existsSync(f));
    const cfg = (cfgFile && readText(cfgFile)) || '';
    const v = cfg.match(/^\s*cheat_database_path\s*=\s*"([^"]*)"/m)?.[1];
    const cheats = !v || v === 'default' ? path.join(d, 'cheats') : v.startsWith(':') ? path.join(d, v.slice(1).replace(/^[\\/]/, '')) : v;
    return { d, cfgFile: cfgFile || path.join(d, 'retroarch.cfg'), cheats };
  },
  /** Nom du cœur tel que RetroArch range les triches (« mGBA », « Snes9x »), d'après « -L cores\x_libretro.dll ». */
  coreName(emu) {
    const core = (emu.args || '').match(/cores[\\/]+([\w-]+)_libretro\.dll/i)?.[1];
    if (!core) return null;
    const info = readText(path.join(path.dirname(emu.exe), 'info', `${core}_libretro.info`)) || '';
    return info.match(/^\s*corename\s*=\s*"([^"]+)"/m)?.[1] || null;
  },
  file(emu, rom) {
    const core = this.coreName(emu);
    if (!core) throw new Error("Cœur RetroArch inconnu : ajoute « -L cores\\…_libretro.dll » aux arguments de l'émulateur.");
    return path.join(this.dirs(emu).cheats, core, `${romStem(rom)}.cht`);
  },
  active(emu, rom) {
    return parseChtEntries(readText(this.file(emu, rom))).filter((e) => e.enable === 'true').map((e) => normCode(e.code));
  },
  canUse: (cheat) => !!cheat.code,
  set(emu, rom, cheat, on) {
    const file = this.file(emu, rom);
    let entries = parseChtEntries(readText(file));
    const key = normCode(cheat.code);
    const same = (e) => normCode(e.code) === key;
    if (on) {
      if (this.single) entries = entries.filter(same);
      const hit = entries.find(same);
      if (hit) hit.enable = 'true';
      else entries.push({ ...(cheat.extra || {}), desc: cheat.desc, code: cheat.code, enable: 'true' });
    } else entries = entries.filter((e) => !same(e));
    writeSafe(file, writeChtEntries(entries));
    if (on) {
      const { cfgFile } = this.dirs(emu);
      const text = readText(cfgFile);
      if (text != null && !/^\s*apply_cheats_after_load\s*=\s*"true"/m.test(text)) {
        writeSafe(cfgFile, /^\s*apply_cheats_after_load\s*=/m.test(text)
          ? text.replace(/^(\s*apply_cheats_after_load\s*=\s*)"[^"]*"/m, '$1"true"')
          : `${text.replace(/\s*$/, '')}${eol(text)}apply_cheats_after_load = "true"${eol(text)}`);
      }
    }
  },
};

const WRITERS = { melonDS, RetroArch: retroArch };
const writerFor = (emu) => WRITERS[profileForExe(emu?.exe)?.name] || null;

/** L'émulateur sait-il recevoir des codes ? */
const supports = (emu) => !!writerFor(emu) && (writerFor(emu) !== retroArch || !!retroArch.coreName(emu));

/** Codes actifs dans l'émulateur pour cette ROM (codes normalisés). */
function activeCheats(emu, rom) {
  const w = writerFor(emu);
  if (!w) return [];
  try { return w.active(emu, rom); } catch { return []; }
}

/** Ajoute (on) ou retire un code. Renvoie la nouvelle liste des codes actifs. */
function useCheat(emu, rom, cheat, on = true) {
  const w = writerFor(emu);
  if (!w) throw new Error(`${emu?.name || 'Cet émulateur'} ne sait pas encore recevoir les codes automatiquement.`);
  if (on && !w.canUse(cheat)) throw new Error(`Ce code n'est pas dans un format que ${emu.name} comprend.`);
  w.set(emu, rom, cheat, on);
  return { active: w.active(emu, rom), file: w.file(emu, rom), single: w.single };
}

module.exports = { supports, activeCheats, useCheat, normCode, parseMch, writeMch, parseChtEntries, writeChtEntries, setIniKey, arPairs, WRITERS };

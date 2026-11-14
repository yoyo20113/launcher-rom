// Mods d'un jeu. Deux sortes :
//  - patch (IPS, BPS, UPS) : appliqué à une COPIE de la ROM au lancement. La ROM d'origine n'est jamais
//    modifiée ; sans mod activé, le jeu se lance comme avant.
//  - dossier (romfs / exefs / cheats ; Switch, 3DS) : copié chez l'émulateur quand on l'active (lib/modfolders.js).
//
//  - Les patchs sont copiés dans le dossier du launcher (on peut supprimer le fichier téléchargé).
//  - Une ROM moddée = un fichier du même nom que l'original, dans un dossier à part, propre à chaque jeu.
//    Il est refait seulement si la ROM ou la liste des mods activés change.
//  - Plusieurs mods s'appliquent l'un après l'autre, dans l'ordre de la liste.
const fs = require('fs');
const path = require('path');
const crypto = require('crypto');
const { findRoot } = require('./modfolders');

const MAX_ROM = 512 * 1024 * 1024; // la ROM est lue en mémoire pour être patchée
const NO_PATCH = /\.(zip|7z|rar|cue|gdi|m3u)$/i;
const MISMATCH = "Ce patch n'est pas fait pour cette ROM (autre version ou autre région ?).";

const CRC_TABLE = (() => {
  const t = new Uint32Array(256);
  for (let n = 0; n < 256; n++) {
    let c = n;
    for (let k = 0; k < 8; k++) c = c & 1 ? 0xedb88320 ^ (c >>> 1) : c >>> 1;
    t[n] = c >>> 0;
  }
  return t;
})();
function crc32(buf) {
  let c = 0xffffffff;
  for (let i = 0; i < buf.length; i++) c = CRC_TABLE[(c ^ buf[i]) & 0xff] ^ (c >>> 8);
  return (c ^ 0xffffffff) >>> 0;
}

/** Format d'un patch d'après son en-tête : 'ips' | 'bps' | 'ups' | null. */
function patchKind(buf) {
  const head = buf.toString('latin1', 0, 5);
  if (head === 'PATCH') return 'ips';
  if (head.startsWith('BPS1')) return 'bps';
  if (head.startsWith('UPS1')) return 'ups';
  return null;
}

/** Nombre à longueur variable de BPS / UPS ; `st.p` avance. */
function varint(buf, st) {
  let data = 0;
  let shift = 1;
  for (;;) {
    if (st.p >= buf.length) throw new Error('Patch tronqué.');
    const x = buf[st.p++];
    data += (x & 0x7f) * shift;
    if (x & 0x80) return data;
    shift *= 128;
    data += shift;
  }
}

function applyIps(rom, patch) {
  let out = Buffer.from(rom);
  const grow = (n) => { if (n > out.length) { const b = Buffer.alloc(n); out.copy(b); out = b; } };
  let i = 5;
  for (;;) {
    if (i + 3 > patch.length) throw new Error('Patch IPS tronqué.');
    if (patch.toString('latin1', i, i + 3) === 'EOF') { i += 3; break; }
    const at = patch.readUIntBE(i, 3);
    const size = patch.readUInt16BE(i + 3);
    i += 5;
    if (size === 0) { // octet répété
      if (i + 3 > patch.length) throw new Error('Patch IPS tronqué.');
      const n = patch.readUInt16BE(i);
      grow(at + n);
      out.fill(patch[i + 2], at, at + n);
      i += 3;
    } else {
      if (i + size > patch.length) throw new Error('Patch IPS tronqué.');
      grow(at + size);
      patch.copy(out, at, i, i + size);
      i += size;
    }
  }
  if (i + 3 <= patch.length) { // taille finale (rare)
    const n = patch.readUIntBE(i, 3);
    if (n < out.length) out = out.subarray(0, n);
  }
  return out;
}

function applyUps(rom, patch) {
  if (patch.length < 18) throw new Error('Patch UPS invalide.');
  if (crc32(patch.subarray(0, patch.length - 4)) !== patch.readUInt32LE(patch.length - 4)) throw new Error('Patch UPS abîmé.');
  const end = patch.length - 12;
  const st = { p: 4 };
  const inSize = varint(patch, st);
  const outSize = varint(patch, st);
  if (rom.length !== inSize || crc32(rom) !== patch.readUInt32LE(end)) throw new Error(MISMATCH);
  const out = Buffer.alloc(outSize);
  rom.copy(out, 0, 0, Math.min(rom.length, outSize));
  let at = 0;
  while (st.p < end) {
    at += varint(patch, st);
    for (;;) {
      if (st.p >= end) throw new Error('Patch UPS tronqué.');
      const x = patch[st.p++];
      if (at < outSize) out[at] ^= x;
      at++;
      if (x === 0) break;
    }
  }
  if (crc32(out) !== patch.readUInt32LE(end + 4)) throw new Error('Le patch UPS a donné un résultat inattendu.');
  return out;
}

function applyBps(rom, patch) {
  if (patch.length < 19) throw new Error('Patch BPS invalide.');
  if (crc32(patch.subarray(0, patch.length - 4)) !== patch.readUInt32LE(patch.length - 4)) throw new Error('Patch BPS abîmé.');
  const end = patch.length - 12;
  const st = { p: 4 };
  const srcSize = varint(patch, st);
  const tgtSize = varint(patch, st);
  const meta = varint(patch, st); // métadonnées : ignorées
  st.p += meta;
  if (rom.length !== srcSize || crc32(rom) !== patch.readUInt32LE(end)) throw new Error(MISMATCH);
  const out = Buffer.alloc(tgtSize);
  let o = 0;
  let srcRel = 0;
  let tgtRel = 0;
  while (st.p < end) {
    const d = varint(patch, st);
    const cmd = d % 4;
    const len = Math.floor(d / 4) + 1;
    if (o + len > tgtSize) throw new Error('Patch BPS invalide.');
    if (cmd === 0) { // SourceRead
      if (o + len > rom.length) throw new Error('Patch BPS invalide.');
      rom.copy(out, o, o, o + len);
      o += len;
    } else if (cmd === 1) { // TargetRead
      if (st.p + len > end) throw new Error('Patch BPS tronqué.');
      patch.copy(out, o, st.p, st.p + len);
      st.p += len;
      o += len;
    } else {
      const v = varint(patch, st);
      const delta = (v % 2 ? -1 : 1) * Math.floor(v / 2);
      if (cmd === 2) { // SourceCopy
        srcRel += delta;
        if (srcRel < 0 || srcRel + len > rom.length) throw new Error('Patch BPS invalide.');
        rom.copy(out, o, srcRel, srcRel + len);
        srcRel += len;
        o += len;
      } else { // TargetCopy : peut recopier ce qu'il vient d'écrire, octet par octet
        tgtRel += delta;
        if (tgtRel < 0) throw new Error('Patch BPS invalide.');
        for (let k = 0; k < len; k++) out[o++] = out[tgtRel++];
      }
    }
  }
  if (crc32(out) !== patch.readUInt32LE(end + 4)) throw new Error('Le patch BPS a donné un résultat inattendu.');
  return out;
}

/** Applique un patch (IPS, BPS ou UPS) à une ROM ; renvoie la ROM modifiée, la ROM donnée reste intacte. */
function applyPatch(rom, patch) {
  const kind = patchKind(patch);
  if (kind === 'ips') return applyIps(rom, patch);
  if (kind === 'bps') return applyBps(rom, patch);
  if (kind === 'ups') return applyUps(rom, patch);
  throw new Error('Format de patch non pris en charge (IPS, BPS ou UPS).');
}

const sha1 = (s) => crypto.createHash('sha1').update(s).digest('hex');

/**
 * `store.data.mods` : { chemin de la ROM -> [{ id, name, file, kind, enabled }] }.
 * `dir` : dossier du launcher pour les patchs copiés (`patches/`) et les ROMs moddées (`roms/`).
 */
function createMods({ store, dir }) {
  const all = () => store.data.mods || {};
  const of = (gamePath) => all()[gamePath] || [];
  const save = (gamePath, list) => {
    const mods = { ...all() };
    if (list.length) mods[gamePath] = list; else delete mods[gamePath];
    store.update({ mods });
  };
  const view = (m) => ({ id: m.id, name: m.name, kind: m.kind, enabled: m.enabled, missing: !fs.existsSync(m.file), emulator: m.installed?.emulator || null });
  const patches = (gamePath) => of(gamePath).filter((m) => m.kind !== 'folder');

  return {
    list: (gamePath) => of(gamePath).map(view),
    get: (gamePath, id) => of(gamePath).find((m) => m.id === id),

    /**
     * Ajoute un mod en dossier (ou une archive .zip / .7z / .rar qui en contient un) : copié chez le launcher,
     * pas encore installé chez l'émulateur. Une archive qui ne contient qu'un patch IPS / BPS / UPS l'ajoute comme patch.
     * Renvoie 'folder' ou 'patch'.
     */
    async addFolder(gamePath, src, extract) {
      const id = crypto.randomBytes(6).toString('hex');
      const home = path.join(dir, 'folders', id);
      const name = path.basename(src).replace(/\.(zip|7z|rar)$/i, '');
      try {
        if (fs.statSync(src).isDirectory()) fs.cpSync(src, home, { recursive: true });
        else await extract(src, home);
        const root = findRoot(home);
        if (!root) {
          const found = [];
          const walk = (d, depth) => { for (const e of fs.readdirSync(d, { withFileTypes: true })) { const f = path.join(d, e.name); if (e.isDirectory()) { if (depth > 0) walk(f, depth - 1); } else if (/\.(ips|bps|ups)$/i.test(e.name)) found.push(f); } };
          walk(home, 3);
          if (!found.length) throw new Error(`« ${name} » ne ressemble pas à un mod : il lui faut un dossier « romfs », « exefs » ou « cheats », ou un patch IPS / BPS / UPS.`);
          for (const f of found) this.add(gamePath, f);
          fs.rmSync(home, { recursive: true, force: true });
          return 'patch';
        }
        save(gamePath, [...of(gamePath), { id, name, file: root, home, kind: 'folder', enabled: false }]);
        return 'folder';
      } catch (e) {
        fs.rmSync(home, { recursive: true, force: true });
        throw e;
      }
    },

    /** Note (ou oublie, avec null) ce que le mod en dossier a copié chez l'émulateur, et l'active en conséquence. */
    setInstalled(gamePath, id, installed) {
      save(gamePath, of(gamePath).map((m) => (m.id === id ? { ...m, installed: installed || undefined, enabled: !!installed } : m)));
      return this.list(gamePath);
    },

    /** Ajoute un patch à un jeu (activé tout de suite). */
    add(gamePath, file) {
      const buf = fs.readFileSync(file);
      const kind = patchKind(buf);
      if (!kind) throw new Error(`« ${path.basename(file)} » n'est pas un patch IPS, BPS ou UPS.`);
      const id = crypto.randomBytes(6).toString('hex');
      const copy = path.join(dir, 'patches', `${id}.${kind}`);
      fs.mkdirSync(path.dirname(copy), { recursive: true });
      fs.writeFileSync(copy, buf);
      save(gamePath, [...of(gamePath), { id, name: path.basename(file).replace(/\.[^.]+$/, ''), file: copy, kind, enabled: true }]);
      return this.list(gamePath);
    },

    setEnabled(gamePath, id, enabled) {
      save(gamePath, of(gamePath).map((m) => (m.id === id ? { ...m, enabled: !!enabled } : m)));
      return this.list(gamePath);
    },

    remove(gamePath, id) {
      const gone = of(gamePath).find((m) => m.id === id);
      if (gone?.home) fs.rmSync(gone.home, { recursive: true, force: true });
      else if (gone) fs.rmSync(gone.file, { force: true });
      save(gamePath, of(gamePath).filter((m) => m.id !== id));
      return this.list(gamePath);
    },

    /**
     * Fichier à donner à l'émulateur : la ROM elle-même sans mod activé, sinon sa copie moddée
     * (refaite seulement si la ROM ou les mods ont changé). Lève une erreur claire si un patch ne va pas.
     */
    resolve(gamePath) {
      const active = patches(gamePath).filter((m) => m.enabled);
      if (!active.length) return gamePath;
      for (const m of active) if (!fs.existsSync(m.file)) throw new Error(`Le mod « ${m.name} » a disparu : retire-le de la liste.`);
      if (NO_PATCH.test(gamePath)) throw new Error('Les mods ne marchent pas sur une ROM compressée (.zip, .7z) ni sur un jeu en plusieurs fichiers (.cue, .gdi, .m3u) : désactive-les ou décompresse la ROM.');
      const st = fs.statSync(gamePath);
      if (st.size > MAX_ROM) throw new Error('Cette ROM est trop grosse pour être patchée (plus de 512 Mo).');

      const out = path.join(dir, 'roms', sha1(gamePath).slice(0, 12), path.basename(gamePath));
      const stamp = sha1(JSON.stringify([gamePath, st.size, st.mtimeMs, active.map((m) => [m.id, fs.statSync(m.file).size])]));
      const stampFile = path.join(dir, 'roms', `${sha1(gamePath).slice(0, 12)}.stamp`);
      try { if (fs.readFileSync(stampFile, 'utf8') === stamp && fs.existsSync(out)) return out; } catch {}

      let rom = fs.readFileSync(gamePath);
      for (const m of active) {
        try {
          rom = applyPatch(rom, fs.readFileSync(m.file));
        } catch (e) {
          throw new Error(`Mod « ${m.name} » : ${e.message}`);
        }
      }
      fs.mkdirSync(path.dirname(out), { recursive: true });
      fs.writeFileSync(`${out}.part`, rom);
      fs.renameSync(`${out}.part`, out);
      fs.writeFileSync(stampFile, stamp);
      return out;
    },
  };
}

module.exports = { createMods, applyPatch, applyIps, applyBps, applyUps, patchKind, crc32 };

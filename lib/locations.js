// Emplacements d'un émulateur : où il range ses données (voir GLOSSARY.md).
// La façon de faire de chaque émulateur est décrite dans son profil (`data`, voir ./profiles.js).
//
// Dossier de données :
//  - mode portable seulement si le marqueur de l'émulateur existe déjà à côté de son exécutable
//    (posé par l'installeur du launcher ou par l'utilisateur) : on ne crée jamais ce marqueur ;
//  - sinon, le premier emplacement standard qui existe (AppData, Documents…) ;
//  - sinon (jamais lancé), là où l'émulateur les créera : l'emplacement standard, ou à côté de
//    l'exécutable pour ceux qui font ainsi (`create: 'exe'`).
//
// Les dossiers système (AppData, LocalAppData, Documents) sont reçus en paramètre : les tests passent
// des dossiers temporaires au lieu de modifier process.env.
const fs = require('fs');
const os = require('os');
const path = require('path');
const { profileForExe } = require('./profiles');

/** Dossiers système de l'utilisateur, lus au moment de l'appel. */
function systemDirs() {
  const home = os.homedir();
  return {
    appdata: process.env.APPDATA || path.join(home, 'AppData', 'Roaming'),
    localappdata: process.env.LOCALAPPDATA || path.join(home, 'AppData', 'Local'),
    documents: path.join(home, 'Documents'),
  };
}

const exists = (p) => fs.existsSync(p);

/**
 * @param {{appdata?, localappdata?, documents?}} [sys]  dossiers système ; ceux absents sont lus sur le système
 */
function createLocations(sys = {}) {
  const dirs = () => ({ ...systemDirs(), ...sys });

  /**
   * Dossier de données d'un émulateur.
   * @param {{exe: string}} emu
   * @returns {{ dir: string, portable: boolean, exists: boolean } | null}  null : émulateur sans emplacements connus
   */
  function dataDir(emu) {
    const data = profileForExe(emu?.exe)?.data;
    if (!data) return null;
    const exeDir = path.dirname(emu.exe);
    for (const p of [].concat(data.portable || [])) {
      const markers = [].concat(p.marker || []); // un seul des marqueurs suffit ; aucun = toujours portable
      const marked = !markers.length || markers.some((m) => exists(path.join(exeDir, m)));
      if (marked && !(p.unless && exists(path.join(exeDir, p.unless)))) {
        const dir = path.join(exeDir, p.dir);
        return { dir, portable: true, exists: exists(dir) };
      }
    }
    const standard = data.standard ? data.standard(dirs(), emu.exe) : [];
    const found = standard.find(exists);
    if (found) return { dir: found, portable: false, exists: true };
    if (data.create === 'exe' || !standard.length) return { dir: exeDir, portable: false, exists: true };
    return { dir: standard[0], portable: false, exists: false };
  }

  return { dataDir };
}

const defaults = createLocations();

module.exports = { createLocations, systemDirs, dataDir: defaults.dataDir };

// Profils d'émulateurs : une seule table pour la détection, le lancement, l'installation et les emplacements.
// Chaque émulateur a son fichier dans ./profils ; ajouter un émulateur = ajouter un fichier et l'ajouter ici.
//   id       identifiant stable du profil
//   exe      regex du nom de l'exécutable (détection)
//   args     modèle d'arguments ({rom} {romdir} {romname} {emudir})
//   source   où télécharger : github | dolphin | retroarch (absent = détection seule ; voir le catalogue dans installer.js)
//   portable fichiers/dossiers créés à côté de l'exécutable par l'installeur (mode portable)
//   cores    (RetroArch) cœurs préférés par console, par ordre ; installCores = ceux installés par le launcher
//   data     où l'émulateur range ses données (voir ./locations.js) :
//              portable  { marker, unless, dir } ou une liste : mode portable si l'un des `marker` existe à côté
//                        de l'exécutable (et pas `unless`) ; les données sont alors dans `dir` (relatif à l'exécutable)
//              standard  (dossiers système, exe) -> emplacements classiques, dans l'ordre de recherche
//              create    'exe' si l'émulateur, jamais lancé, créera ses données à côté de son exécutable
//                        (sinon : premier emplacement standard)
const path = require('path');
const autres = require('./profils/autres');

const PROFILES = [
  require('./profils/retroarch'),
  require('./profils/dolphin'),
  require('./profils/pcsx2'),
  require('./profils/duckstation'),
  require('./profils/ppsspp'),
  require('./profils/cemu'),
  require('./profils/ryujinx'),
  require('./profils/yuzu'),
  require('./profils/azahar'),
  require('./profils/melonds'),
  ...autres.filter((p) => !['redream', 'mame'].includes(p.id)),
  require('./profils/flycast'),
  ...autres.filter((p) => ['redream', 'mame'].includes(p.id)),
];

/** Consoles d'un profil. RetroArch : celles qui ont au moins un cœur installé par le launcher. */
function systemsOf(p) {
  if (!p.cores) return p.systems;
  return Object.entries(p.cores).filter(([, list]) => list.some((c) => p.installCores.includes(c))).map(([s]) => s);
}

/** Profil d'après le nom de l'exécutable (undefined si inconnu). */
const profileForExe = (exe) => (exe ? PROFILES.find((p) => p.exe.test(path.basename(exe))) : undefined);

module.exports = { PROFILES, systemsOf, profileForExe };

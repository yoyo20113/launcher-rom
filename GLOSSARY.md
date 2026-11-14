# Glossaire

- **Console** (`system`) : une machine de jeu reconnue (voir `lib/systems.js`).
- **Émulateur** : un programme configuré (`exe`, `args`, consoles gérées). Plusieurs entrées peuvent partager le même `exe` (cœurs RetroArch).
- **Registre d'émulateurs** (`lib/registry.js`) : module qui possède `emulators`, `defaults` et `stats`. Il décide quel émulateur lance un jeu ; il ne lance aucun processus.
- **Émulateur par défaut** : pour une console gérée par plusieurs émulateurs, celui à utiliser sans demander. Absent = « demander à chaque fois ».
- **Profil d'émulateur** (`lib/profiles.js`) : une entrée de la table unique qui décrit un émulateur connu (exécutable, consoles, arguments, et si installable : source de téléchargement, mode portable). Sert à la détection, au lancement et au catalogue.
- **Catalogue** : les profils qui ont une `source` ; dérivé, pas une liste séparée.
- **Store** (`lib/store.js`) : seul écrivain de `config.json`. Seam : adapter fichier ou mémoire.
- **Installé** (`config.installed`) : versions des émulateurs du catalogue ; hors du registre, écrit par `main.js` (futur module Installation).
- **Identité d'un jeu** (`lib/identify.js`) : le jeu officiel qu'un fichier contient (`{ title, by }`), trouvé par son contenu (`lib/romid.js`) dans la **base des jeux** (`lib/gamedb.js`, listes No-Intro / Redump). `by` dit avec quelle certitude : `manual`, `crc`, `serial`, `id`, `name` (sûrs), `guess` (à vérifier), `null` (non reconnu).
- **Titre officiel** : nom No-Intro / Redump d'un jeu (« Legend of Zelda, The - A Link to the Past (France) »). Sert au nom affiché, aux jaquettes, aux succès, aux triches et aux manuels.

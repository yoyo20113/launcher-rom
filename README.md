# Launcher ROM

Un launcher qui rassemble tous tes émulateurs : tu choisis un jeu, il se lance tout seul avec le bon émulateur.

Version Android (téléphones, tablettes, Android TV) : dossier [`mobile/`](mobile/README.md).

## Installer (pour jouer)

Lance **`Launcher-ROM-Setup-<version>.exe`** : un installeur Windows classique (choix du dossier, raccourcis, désinstallation dans les Paramètres Windows). Rien d'autre à installer, pas besoin de Node.js.

La base de jaquettes (~1,7 Go) n'est pas dans l'installeur : **Réglages → Base de jaquettes → Télécharger**. Elle va dans les données de l'app (`%APPDATA%\launcher-rom\jaquettes`).

### Créer l'installeur

```bash
npm run dist
```

Il sort dans `dist\` (`dist\win-unpacked\` contient la version non installée, pour essayer). C'est **ce fichier-là** qu'on distribue, jamais le dossier du projet zippé : les `.bat`, les scripts PowerShell et `node_modules` en vrac sont signalés par les antivirus (détections « heuristiques », fausses alertes).

L'installeur n'est pas signé (il faut un certificat de signature de code payant). Windows SmartScreen peut donc afficher « Windows a protégé votre ordinateur » : *Informations complémentaires → Exécuter quand même*. Pour le signer : définir `CSC_LINK` (chemin du certificat .pfx) et `CSC_KEY_PASSWORD` avant `npm run dist`, electron-builder s'occupe du reste.

## Lancer depuis le code (développement)

Double-clique sur **`setup.bat`** : il installe les dépendances (`node_modules`, Electron compris) et télécharge la base de jaquettes (`jaquettes\`, ~1,7 Go, seulement si elle n'est pas déjà là ; `setup.bat --covers` la refait). Puis :

```bash
npm start
```

Sans le script : `npm install` (puis `npm run covers` pour les jaquettes).

## Premier démarrage

1. **Réglages → Dossiers de ROMs** : ajoute le ou les dossiers qui contiennent tes jeux.
2. **Réglages → Émulateurs fournis → Tout installer** (ou « Installer » un par un). Le launcher télécharge la dernière version de chaque émulateur depuis sa source officielle, l'installe en mode portable et le configure tout seul.
3. Retourne aux jeux et double-clique sur un jeu (ou appuie sur Entrée).

Tu as déjà tes propres émulateurs ? Utilise **Détecter dans un dossier…** : Ryujinx, Project64, Mesen, mGBA, Snes9x, MAME, etc. sont aussi reconnus.

### Émulateurs fournis

| Émulateur | Consoles | Source |
|---|---|---|
| RetroArch + 7 cœurs | NES, SNES, N64, GB/GBC/GBA, Mega Drive, Master System, Game Gear, Arcade | buildbot.libretro.com |
| DuckStation | PS1 | GitHub stenzek/duckstation |
| PCSX2 | PS2 | GitHub PCSX2/pcsx2 |
| Dolphin | GameCube, Wii | dolphin-emu.org |
| PPSSPP | PSP | GitHub hrydgard/ppsspp |
| melonDS | DS | GitHub melonDS-emu/melonDS |
| Azahar | 3DS | GitHub azahar-emu/azahar |
| Cemu | Wii U | GitHub cemu-project/Cemu |
| Flycast | Dreamcast | GitHub flyinghead/flycast |

Ils sont installés dans le dossier `emulateurs` des données de l'app (modifiable dans les réglages). **Mettre à jour** écrase le programme mais garde tes réglages et tes sauvegardes.

⚠ **Les BIOS, clés et jeux ne sont pas fournis** : BIOS PS1/PS2 (à mettre dans le dossier `bios` de DuckStation / PCSX2), clés Wii U, jeux 3DS déchiffrés, BIOS Dreamcast pour certains jeux. La Switch n'est pas fournie (elle demande les clés et le firmware de ta console).

## Déchiffreur Azahar

L'onglet **🔓 Déchiffreur Azahar** (barre de gauche) déchiffre une ROM 3DS (`.3ds`, `.cci`, `.cxi`) et range la copie directement dans le dossier de ROMs choisi, sous le nom `Jeu (déchiffré).3ds`. La ROM d'origine n'est pas modifiée.

- Les clés ne sont pas fournies : il faut ton `aes_keys.txt` (celui d'Azahar, dans `user\sysdata`, trouvé automatiquement s'il est installé par le launcher ; sinon bouton « Choisir… »).
- Non pris en charge : `.cia`, jeux eShop à seed, clés fixes (message d'erreur explicite).
- Une ROM déjà déchiffrée est simplement copiée.

## Comment la console est reconnue

- Par l'extension quand elle est unique : `.sfc` → Super Nintendo, `.gba` → GBA, `.nds`, `.rvz`, `.nsp`…
- Par le nom du dossier pour les formats partagés (`.iso`, `.chd`, `.zip`…) : `ROMs\PS2\jeu.iso` → PS2.
- Ou en forçant la console d'un dossier dans les réglages.
- Sinon, pour un `.iso` / `.bin` / `.cso` / `.rvz`… rangé ailleurs : par son contenu (en-tête GameCube / Wii, `SYSTEM.CNF` PS1 / PS2, `PARAM.SFO` PSP).

## Comment le nom du jeu est reconnu

Le launcher identifie le jeu **d'après le contenu du fichier**, pas d'après son nom, en le comparant aux listes officielles No-Intro (cartouches) et Redump (disques) de [libretro-database](https://github.com/libretro/libretro-database). Ces listes sont téléchargées au premier besoin et gardées 30 jours ; hors ligne, la précédente sert.

Du plus sûr au moins sûr :

1. **Empreinte** (CRC32) : NES, SNES, N64, GB/GBC/GBA, Mega Drive, Master System, Game Gear. Pour un `.zip` / `.7z`, le CRC est lu dans le sommaire de l'archive (rien n'est décompressé). `.chd` de PS2 / PSP : empreinte SHA-1 de son en-tête.
2. **Code du jeu dans l'en-tête** : GameCube / Wii (`GALE01`, aussi en `.rvz`, `.wbfs`, `.gcz`, `.ciso`), DS, GBA, N64, 3DS (`CTR-P-…`), PS1 / PS2 (`SYSTEM.CNF`, aussi en `.bin` + `.cue` et `.cso`), PSP, Dreamcast (`.gdi`), Wii U (`meta.xml`). Switch : id de titre dans le nom ou dans le ticket du `.nsp`. Arcade : nom court du zip (`sf2ce`).
3. **Nom de fichier identique** à un titre officiel.
4. **Nom ressemblant** : le jeu est marqué « À vérifier » ; le nom du fichier reste affiché, la jaquette est celle du titre proposé.

La page du jeu indique comment il a été reconnu. Un clic sur cette pastille (ou clic droit → **Ce n'est pas le bon jeu ?**) ouvre une recherche dans la liste officielle de la console : choisis le bon jeu, ou « Aucun de ceux-là » pour un hack ou une traduction absents des listes. Ce choix passe avant tout le reste.

Ce qui est lu dans chaque fichier est gardé en cache (taille + date) : seuls les fichiers nouveaux ou modifiés sont relus, en tâche de fond après le scan.

Pour les jeux sur plusieurs fichiers, seul le fichier d'index est listé : le `.cue` (et non ses `.bin`), le `.gdi`, ou le `.m3u` d'un jeu multi-CD.

## Jaquettes

Mets une image (`.png`, `.jpg` ou `.webp`) qui porte **le même nom que la ROM** :
- à côté de la ROM, ou
- dans un sous-dossier `covers\` du dossier de la ROM, ou
- dans `covers\` à la racine du dossier de ROMs.

Sinon, la jaquette est prise dans la **base de jaquettes** du launcher (dossier `jaquettes\`, ~40 000 images, ~1,7 Go) : jusqu'à 5000 jeux par console, les plus diffusés, pour toutes les consoles des émulateurs fournis + la Switch. Elle n'est pas dans le dépôt git ; pour la construire ou la mettre à jour :

```bash
npm run covers
npm run covers -- --only snes,switch
```

La jaquette est retrouvée d'après le nom de la ROM, même s'il n'est pas exactement celui de la base :
- tags ignorés (`(USA)`, `(Rev 1)`, `[!]`, `(Disc 1)`…) : la jaquette d'une autre région du même jeu convient ;
- `Legend of Zelda, The` = `The Legend of Zelda`, `Final Fantasy VII` = `Final Fantasy 7`, `super_mario_world`, `&` / `and`, accents ;
- petites fautes (`Super Mario Wrld`) et noms abrégés (`Pokemon Red` → *Pokemon - Red Version*, `Cadence of Hyrule` → *Cadence of Hyrule: Crypt of the NecroDancer…*) ;
- noms de ROMs téléchargées : signature finale (`- ROM Hélio`, `- Nufan`), version (`v13.0.2`), `Incl. 4 Dlcs`, `Eur`, `SuperXCi` ;
- sigles : `SSBU`, `BOTW`, `MK8D`, `ACNH`… (le jeu le plus diffusé l'emporte) ;
- **Wii U décompressé** (`code\U-King.rpx`) : titre lu dans `meta\meta.xml` ;
- **Switch** : l'id de titre dans le nom (`Jeu [0100…000][v0].nsp`, mises à jour comprises) ;
- **Arcade** : le nom court du zip (`sf2ce.zip` → *Street Fighter II' Champion Edition*).

Sources : [libretro-thumbnails](https://github.com/libretro-thumbnails) (jaquettes), [titledb](https://github.com/blawar/titledb) (icônes eShop Switch), base FBNeo de [libretro-database](https://github.com/libretro/libretro-database) (noms courts arcade).

## Contrôles

| Action | Clavier | Manette |
|---|---|---|
| Naviguer | Flèches | Croix / stick |
| Lancer | Entrée / double-clic | A |
| Console précédente / suivante | Page↑ / Page↓ | LB / RB |
| Rechercher | `/` | |
| Favori / jeu au hasard | `F` / `R` | |
| Retour (page d'un jeu) | Échap / Retour | B |
| Aide des raccourcis | `?` | |
| Plein écran | F11 | |

## Arguments des émulateurs

`{rom}` chemin complet · `{romdir}` dossier de la ROM · `{romname}` nom sans extension · `{emudir}` dossier de l'émulateur.

## Tests

```bash
npm test
```

## Licence

[MIT](LICENSE) © 2026 yoyo20113. Les émulateurs téléchargés par le launcher gardent leur propre licence.

# Launcher ROM pour Android

La version téléphone du launcher : tu choisis le dossier de tes ROMs, l'app trouve les jeux, leurs jaquettes, et lance chaque jeu dans le bon émulateur Android.

## Ce qu'elle fait

- **Bibliothèque** : grille de jaquettes, filtre par console (puces en haut), recherche, favoris (appui long sur un jeu ou bouton ★), « Continuer » avec les derniers jeux lancés, jeu au hasard.
- **Page d'un jeu** (un appui) : **▶ Jouer**, favori, « Ouvrir avec… », et un émulateur propre à ce jeu si besoin.
- **Émulateurs** : ceux installés sont détectés tout seuls. Un émulateur par console (« Auto » = le meilleur installé), cœur RetroArch par console, et émulateurs personnalisés (nom de paquet + façon de passer le jeu).
- **Manette / Android TV** : croix ou stick pour naviguer, A valider, B retour, LB / RB console précédente / suivante, Y favori.

La reconnaissance des consoles et des titres est **le même code que la version PC** (`lib/systems.js`, `lib/titlematch.js`, copiés par `npm run sync`) :

- par l'extension quand elle est propre à une console (`.sfc`, `.gba`, `.nds`, `.nsp`…) ;
- par le nom du dossier pour les formats partagés : `ROMs/PS2/jeu.iso`, `ROMs/GameCube/jeu.iso` ;
- ou en imposant la console d'un dossier (Réglages → Dossiers de ROMs).

Contrairement au PC, le contenu des fichiers n'est pas lu : un `.iso` rangé hors d'un dossier de console n'est pas reconnu.

### Jaquettes

Pas de base de 1,7 Go sur le téléphone : la liste des jaquettes de chaque console (libretro-thumbnails) est téléchargée au premier besoin et gardée 14 jours, les images restent en cache. Une image du même nom que la ROM (à côté, dans `covers/`, ou `covers/<console>/` à la racine du dossier) passe avant. Désactivable dans les réglages.

### Émulateurs reconnus

| Émulateur | Consoles | Le jeu lui est passé |
|---|---|---|
| RetroArch (64 bits / 32 bits) | NES, SNES, N64, GB/GBC/GBA, DS, PS1, PSP, Mega Drive, Master System, Game Gear, Dreamcast, Arcade | chemin de fichier + cœur |
| DuckStation | PS1 | URI |
| NetherSX2 / AetherSX2 | PS2 | URI |
| PPSSPP | PSP | URI |
| Dolphin | GameCube, Wii | URI |
| melonDS / DraStic | DS | URI / chemin |
| Azahar | 3DS | URI |
| Eden | Switch | URI |
| Flycast | Dreamcast, Arcade | URI |
| Mupen64Plus FZ | N64 | URI |

Sinon : **Ouvrir avec…** (Android propose les apps capables d'ouvrir le fichier), ou un émulateur personnalisé.

⚠ Les noms d'activités viennent de la documentation des émulateurs et des autres frontends ; ils n'ont pas encore été essayés un par un sur un téléphone. Si un émulateur refuse un jeu, l'app propose « Ouvrir avec… ».

**RetroArch** a besoin du *chemin* de la ROM : choisis un dossier de la mémoire interne ou de la carte SD (pas « Téléchargements » via le raccourci, ni un dossier cloud), donne à RetroArch l'accès à tous les fichiers, et installe ses cœurs (Menu principal → Charger un cœur → Télécharger un cœur).

### Pas dans la version Android

Installation automatique des émulateurs (Android ne le permet pas : « Obtenir » ouvre leur page), déchiffreur 3DS, mods et patchs, sauvegardes, succès RetroAchievements, Shop, BIOS & clés. Les jeux, BIOS et clés ne sont pas fournis.

## Installer sur ton téléphone (le plus simple)

Double-clique sur **`Installer sur mon telephone.bat`** (dans ce dossier `mobile`). Il faut seulement **Node.js 22+**. Le script :

1. prend Java 21 et le SDK Android déjà présents (Android Studio…), sinon les télécharge depuis leurs sources officielles (Adoptium, Google : ~600 Mo la première fois) dans `%LOCALAPPDATA%\LauncherROM-Android`. Rien n'est installé dans Windows : supprimer ce dossier enlève tout. Il te demande d'accepter les conditions du SDK Android de Google ;
2. construit l'app (`mobile\dist\Launcher-ROM.apk`) ; la première fois, compte plusieurs minutes ;
3. l'installe et l'ouvre :
   - **par câble** si le téléphone est branché en USB avec le *Débogage USB* activé (Paramètres → À propos du téléphone → 7 appuis sur « Numéro de build », puis Options pour les développeurs → Débogage USB) ;
   - **sans câble** : appuie sur `W`, puis ouvre sur le téléphone l'adresse affichée (même Wi-Fi que le PC) et installe l'APK téléchargé (autorise ton navigateur à « installer des applications inconnues »).

Pour une nouvelle version : relance le même fichier, l'app est mise à jour sans perdre tes réglages.

## Construire l'APK à la main

Il faut **Node.js 22+** et **Android Studio** (il apporte le JDK 21 et le SDK Android).

```bash
cd mobile
npm install
npm run android
```

`npm run android` copie le code commun et l'interface dans le projet Android, puis l'ouvre dans Android Studio : bouton ▶ pour l'installer sur un téléphone branché (débogage USB activé), ou *Build → Build APK(s)*.

Sans ouvrir Android Studio (SDK déjà installé, `ANDROID_HOME` défini) :

```bash
npm run apk
```

L'APK sort dans `mobile/dist/Launcher-ROM-<version>.apk`. C'est un APK de test (signé avec la clé de débogage) : à installer en autorisant les « sources inconnues ». Pour une version signée : *Build → Generate Signed App Bundle / APK* dans Android Studio.

Sans rien installer : le workflow GitHub **APK Android** (`.github/workflows/android.yml`) construit l'APK à chaque modification de `mobile/` poussée sur GitHub ; il se télécharge dans l'onglet *Actions*, section *Artifacts*.

## Travailler sur l'interface

```bash
npm run preview
```

Ouvre l'app sur http://localhost:5180 en **mode démo** (faux dossier de ROMs, lancements simulés), pratique avec l'affichage téléphone des outils de développement du navigateur.

Après chaque modification de `www/` : `npm run sync` (ou `npm run android`) pour la copier dans le projet Android.

## Organisation

| Fichier | Rôle |
|---|---|
| `www/index.html`, `www/css/app.css` | interface |
| `www/js/app.js` | écrans, scan, lancement |
| `www/js/library.js` | fichiers → jeux (console, nom, jaquette locale) |
| `www/js/emulators.js` | émulateurs Android et Intents de lancement |
| `www/js/covers.js` | jaquettes en ligne |
| `www/js/nav.js` | navigation à la croix / manette |
| `www/js/native.js` | pont vers Android, mode démo |
| `android/app/src/main/java/com/launcherrom/mobile/LauncherPlugin.java` | dossiers (Storage Access Framework), scan, miniatures, émulateurs installés, lancement |
| `scripts/sync-shared.js` | copie `lib/systems.js` et `lib/titlematch.js` de la version PC |
| `Installer sur mon telephone.bat`, `scripts/installer-telephone.ps1` | outils, construction et installation en un double-clic |
| `scripts/share-apk.js` | envoi de l'APK au téléphone par le Wi-Fi |

## Tests

```bash
npm test
```

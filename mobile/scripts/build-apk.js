// Construit l'APK de test (debug) avec Gradle, puis le copie dans mobile/dist/Launcher-ROM-<version>.apk.
// Il faut le JDK 21 et le SDK Android (le plus simple : installer Android Studio).
const { spawnSync } = require('child_process');
const fs = require('fs');
const path = require('path');

const ANDROID = path.join(__dirname, '..', 'android');
const { version } = require('../package.json');
const gradlew = process.platform === 'win32' ? 'gradlew.bat' : './gradlew';

const r = spawnSync(gradlew, ['assembleDebug'], { cwd: ANDROID, stdio: 'inherit', shell: process.platform === 'win32' });
if (r.status !== 0) {
  console.error('\nÉchec de la construction. Vérifie que Android Studio (ou le JDK 21 + le SDK Android) est installé,');
  console.error('et que ANDROID_HOME pointe vers le SDK (ou ouvre le projet avec `npm run android`).');
  process.exit(r.status || 1);
}
const apk = path.join(ANDROID, 'app', 'build', 'outputs', 'apk', 'debug', 'app-debug.apk');
const out = path.join(__dirname, '..', 'dist', `Launcher-ROM-${version}.apk`);
fs.mkdirSync(path.dirname(out), { recursive: true });
fs.copyFileSync(apk, out);
console.log(`\nAPK prêt : ${out}`);

// Copie dans www/shared/ le code commun avec la version PC (../lib), emballé pour le navigateur :
//   lib/systems.js    -> www/shared/systems.js     (window.LRShared.systems)
//   lib/titlematch.js -> www/shared/titlematch.js  (window.LRShared.titlematch)
//   @capacitor/core   -> www/shared/capacitor.js
// Une seule source : une console ajoutée ou une règle de reconnaissance des titres changée côté PC
// arrive aussi sur Android au prochain `npm run sync`.
const fs = require('fs');
const path = require('path');

const LIB = path.join(__dirname, '..', '..', 'lib');
const OUT = path.join(__dirname, '..', 'www', 'shared');
const FILES = { systems: 'systems.js', titlematch: 'titlematch.js' };

fs.mkdirSync(OUT, { recursive: true });
for (const [name, file] of Object.entries(FILES)) {
  const src = fs.readFileSync(path.join(LIB, file), 'utf8');
  if (/\brequire\(/.test(src)) throw new Error(`${file} dépend d'un autre module : il ne peut pas tourner tel quel dans le navigateur`);
  const wrapped = `// Généré par scripts/sync-shared.js depuis lib/${file} : ne pas modifier ici.
(function (root) {
var module = { exports: {} };
var exports = module.exports;
${src}
(root.LRShared = root.LRShared || {})[${JSON.stringify(name)}] = module.exports;
})(typeof window !== 'undefined' ? window : globalThis);
`;
  fs.writeFileSync(path.join(OUT, file), wrapped);
}
// Capacitor (pont JS <-> Android) en version navigateur, sans bundler : window.capacitorExports
fs.copyFileSync(require.resolve('@capacitor/core/dist/capacitor.js'), path.join(OUT, 'capacitor.js'));
console.log(`Code commun copié dans ${path.relative(process.cwd(), OUT) || OUT}`);

// Met l'APK à disposition du téléphone par le Wi-Fi (sans câble) : node scripts/share-apk.js <fichier.apk>
// Le téléphone ouvre l'adresse affichée dans son navigateur et télécharge l'APK.
const http = require('http');
const fs = require('fs');
const os = require('os');
const path = require('path');

const apk = path.resolve(process.argv[2] || '');
if (!fs.existsSync(apk)) {
  console.error(`APK introuvable : ${apk}`);
  process.exit(1);
}
const PORT = Number(process.env.PORT) || 8765;
const name = path.basename(apk);

const page = `<!doctype html><html lang="fr"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1">
<title>Launcher ROM</title><style>
body{font:17px/1.5 system-ui,sans-serif;background:#101218;color:#e8eaf0;margin:0;padding:32px 20px;text-align:center}
a{display:inline-block;margin:24px 0;padding:16px 28px;border-radius:12px;background:#5b8cff;color:#fff;font-weight:700;text-decoration:none}
ol{text-align:left;max-width:440px;margin:0 auto;color:#8b91a5}</style></head><body>
<h1>Launcher ROM</h1><a href="/${encodeURIComponent(name)}">Télécharger l'app</a>
<ol><li>Appuie sur le bouton, puis ouvre le fichier téléchargé.</li>
<li>Si Android bloque : autorise ton navigateur à « installer des applications inconnues », puis rouvre le fichier.</li>
<li>Installe, puis ouvre « Launcher ROM ».</li></ol></body></html>`;

http.createServer((req, res) => {
  if (req.url === '/' || req.url === '/index.html') {
    res.writeHead(200, { 'Content-Type': 'text/html; charset=utf-8' });
    res.end(page);
  } else if (decodeURIComponent(req.url.slice(1)) === name) {
    res.writeHead(200, {
      'Content-Type': 'application/vnd.android.package-archive',
      'Content-Length': fs.statSync(apk).size,
      'Content-Disposition': `attachment; filename="${name}"`,
    });
    fs.createReadStream(apk).pipe(res);
    console.log('  -> Le téléphone télécharge l\'APK.');
  } else {
    res.writeHead(404);
    res.end();
  }
}).listen(PORT, '0.0.0.0', () => {
  const ips = Object.values(os.networkInterfaces()).flat()
    .filter((i) => i && i.family === 'IPv4' && !i.internal && !/^169\.254\./.test(i.address))
    .map((i) => i.address);
  console.log('\nSur ton téléphone (connecté au même Wi-Fi que ce PC), ouvre dans le navigateur :\n');
  for (const ip of ips) console.log(`    http://${ip}:${PORT}`);
  console.log('\nSi Windows demande d\'autoriser Node.js sur le réseau : accepte pour « Réseaux privés ».');
  console.log('Ferme cette fenêtre quand l\'app est installée.\n');
});

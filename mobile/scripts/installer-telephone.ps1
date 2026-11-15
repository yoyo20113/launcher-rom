# Construit l'app Android et l'installe sur le téléphone, tout seul.
# Lancé par « Installer sur mon telephone.bat » (double-clic).
#
#   1. Java 21 et le SDK Android : ceux déjà présents (Android Studio…), sinon téléchargés depuis leurs
#      sources officielles (Adoptium, Google) dans %LOCALAPPDATA%\LauncherROM-Android. Rien n'est installé
#      dans Windows : supprimer ce dossier enlève tout.
#   2. Construction de l'APK (mobile\dist\Launcher-ROM.apk).
#   3. Installation : par câble USB (débogage USB) si le téléphone est branché, sinon par le Wi-Fi
#      (le téléphone télécharge l'APK depuis ce PC).

# 'Continue' : sous Windows PowerShell 5.1, 'Stop' transforme en erreur fatale le moindre message d'un
# programme externe sur sa sortie d'erreur (adb, gradle…). Chaque étape vérifie elle-même son résultat.
$ErrorActionPreference = 'Continue'
$ProgressPreference = 'SilentlyContinue'
[Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12

$Mobile = Split-Path -Parent $PSScriptRoot
$Tools = Join-Path $env:LOCALAPPDATA 'LauncherROM-Android'
$AppId = 'com.launcherrom.mobile'

function Step($text) { Write-Host ''; Write-Host "==> $text" -ForegroundColor Cyan }
function Info($text) { Write-Host "    $text" }
function Fail($text) {
  Write-Host ''
  Write-Host "ERREUR : $text" -ForegroundColor Red
  exit 1
}

function Download($url, $dest, $label) {
  Info "Téléchargement de $label…"
  $tmp = "$dest.part"
  try {
    Invoke-WebRequest -Uri $url -OutFile $tmp -UseBasicParsing -ErrorAction Stop
  } catch {
    Fail "téléchargement de $label impossible ($($_.Exception.Message)). Vérifie la connexion Internet et relance."
  }
  Move-Item -Force $tmp $dest
}

function Unzip($zip, $dest) {
  New-Item -ItemType Directory -Force $dest | Out-Null
  # tar (fourni avec Windows 10/11) est bien plus rapide qu'Expand-Archive
  & tar.exe -xf $zip -C $dest
  if ($LASTEXITCODE -ne 0) { Expand-Archive -Force $zip $dest }
}

function JavaMajor($dir) {
  $exe = Join-Path $dir 'bin\java.exe'
  if (-not (Test-Path $exe)) { return 0 }
  $out = cmd /c "`"$exe`" -version 2>&1" | Out-String
  if ($out -match 'version "(\d+)') { return [int]$Matches[1] }
  return 0
}

New-Item -ItemType Directory -Force $Tools | Out-Null

# ---------- Node.js ----------
Step 'Vérification de Node.js'
if (-not (Get-Command node -ErrorAction SilentlyContinue)) {
  Fail "Node.js n'est pas installé. Installe la version LTS depuis https://nodejs.org puis relance."
}
$nodeMajor = [int]((& node -v).TrimStart('v').Split('.')[0])
if ($nodeMajor -lt 22) { Fail "Node.js $(& node -v) est trop ancien : il faut la version 22 ou plus (https://nodejs.org)." }
Info "Node.js $(& node -v)"

if (-not (Test-Path (Join-Path $Mobile 'node_modules\@capacitor\cli'))) {
  Step 'Installation des dépendances (npm install)'
  Push-Location $Mobile
  & npm.cmd install
  $code = $LASTEXITCODE
  Pop-Location
  if ($code -ne 0) { Fail 'npm install a échoué.' }
}

# ---------- Java 21 ----------
Step 'Java 21'
$jdkCandidates = @($env:JAVA_HOME, "$env:ProgramFiles\Android\Android Studio\jbr", (Join-Path $Tools 'jdk')) | Where-Object { $_ }
$Jdk = $jdkCandidates | Where-Object { (JavaMajor $_) -ge 21 } | Select-Object -First 1
if (-not $Jdk) {
  $zip = Join-Path $Tools 'jdk.zip'
  Download 'https://api.adoptium.net/v3/binary/latest/21/ga/windows/x64/jdk/hotspot/normal/eclipse' $zip 'Java 21 (Eclipse Temurin, ~200 Mo)'
  $tmp = Join-Path $Tools 'jdk-tmp'
  if (Test-Path $tmp) { Remove-Item -Recurse -Force $tmp }
  Unzip $zip $tmp
  $inner = Get-ChildItem $tmp -Directory | Select-Object -First 1
  $Jdk = Join-Path $Tools 'jdk'
  if (Test-Path $Jdk) { Remove-Item -Recurse -Force $Jdk }
  Move-Item $inner.FullName $Jdk
  Remove-Item -Recurse -Force $tmp, $zip
  if ((JavaMajor $Jdk) -lt 21) { Fail 'Java téléchargé mais inutilisable.' }
}
Info "Java : $Jdk"
$env:JAVA_HOME = $Jdk

# ---------- SDK Android ----------
Step 'SDK Android'
$sdkCandidates = @($env:ANDROID_HOME, $env:ANDROID_SDK_ROOT, "$env:LOCALAPPDATA\Android\Sdk", (Join-Path $Tools 'sdk')) | Where-Object { $_ }
$Sdk = $sdkCandidates | Where-Object { Test-Path (Join-Path $_ 'platforms') } | Select-Object -First 1
if (-not $Sdk) { $Sdk = Join-Path $Tools 'sdk' }
$sdkManager = Join-Path $Sdk 'cmdline-tools\latest\bin\sdkmanager.bat'

if (-not (Test-Path $sdkManager) -and -not (Test-Path (Join-Path $Sdk 'platforms'))) {
  # Outils en ligne de commande de Google : la version la plus récente listée par le dépôt officiel
  $build = '16111833'
  try {
    $xml = (Invoke-WebRequest -Uri 'https://dl.google.com/android/repository/repository2-3.xml' -UseBasicParsing -ErrorAction Stop).Content
    $builds = [regex]::Matches($xml, 'commandlinetools-win-(\d+)_latest\.zip') | ForEach-Object { [long]$_.Groups[1].Value }
    if ($builds) { $build = ($builds | Measure-Object -Maximum).Maximum }
  } catch { }
  $zip = Join-Path $Tools 'cmdline-tools.zip'
  Download "https://dl.google.com/android/repository/commandlinetools-win-$($build)_latest.zip" $zip 'les outils Android de Google (~150 Mo)'
  $tmp = Join-Path $Tools 'cmdline-tmp'
  if (Test-Path $tmp) { Remove-Item -Recurse -Force $tmp }
  Unzip $zip $tmp
  New-Item -ItemType Directory -Force (Join-Path $Sdk 'cmdline-tools') | Out-Null
  $latest = Join-Path $Sdk 'cmdline-tools\latest'
  if (Test-Path $latest) { Remove-Item -Recurse -Force $latest }
  Move-Item (Join-Path $tmp 'cmdline-tools') $latest
  Remove-Item -Recurse -Force $tmp, $zip
}

$licenses = Join-Path $Sdk 'licenses'
if (-not (Test-Path (Join-Path $licenses 'android-sdk-license'))) {
  if (-not (Test-Path $sdkManager)) { Fail "SDK Android trouvé dans $Sdk mais sans ses licences : ouvre Android Studio une fois (SDK Manager), puis relance." }
  Write-Host ''
  Write-Host '    Le SDK Android de Google a ses conditions d''utilisation :' -ForegroundColor Yellow
  Write-Host '    https://developer.android.com/studio/terms' -ForegroundColor Yellow
  $answer = Read-Host '    Tape O puis Entrée pour les accepter et continuer'
  if ($answer -notmatch '^\s*[oOyY]') { Fail 'Conditions non acceptées : rien de plus n''est installé.' }
  ("y`n" * 40) | & $sdkManager "--sdk_root=$Sdk" --licenses | Out-Null
}
if (-not (Test-Path (Join-Path $Sdk 'platform-tools\adb.exe')) -or -not (Test-Path (Join-Path $Sdk 'platforms\android-36'))) {
  if (Test-Path $sdkManager) {
    Info 'Installation de la plateforme Android et des outils (~200 Mo)…'
    ("y`n" * 10) | & $sdkManager "--sdk_root=$Sdk" 'platform-tools' 'platforms;android-36' | Out-Null
    if ($LASTEXITCODE -ne 0) { Fail 'Installation du SDK Android impossible.' }
  } else {
    Info 'Plateforme Android 36 absente : Gradle la téléchargera pendant la construction.'
  }
}
Info "SDK : $Sdk"
$env:ANDROID_HOME = $Sdk
$env:ANDROID_SDK_ROOT = $Sdk
$env:Path = "$Jdk\bin;$Sdk\platform-tools;$env:Path"
# Pour Android Studio aussi (fichier local, ignoré par git)
Set-Content -Encoding ASCII (Join-Path $Mobile 'android\local.properties') ("sdk.dir=" + ($Sdk -replace '\\', '\\'))

# ---------- Construction ----------
Step "Construction de l'app (la première fois : plusieurs minutes, Gradle se télécharge)"
Push-Location $Mobile
& npm.cmd run sync
$code = $LASTEXITCODE
Pop-Location
if ($code -ne 0) { Fail 'Préparation des fichiers de l''app impossible (npm run sync).' }
Push-Location (Join-Path $Mobile 'android')
& .\gradlew.bat assembleDebug
$code = $LASTEXITCODE
Pop-Location
if ($code -ne 0) { Fail 'La construction de l''APK a échoué (messages ci-dessus).' }
$builtApk = Join-Path $Mobile 'android\app\build\outputs\apk\debug\app-debug.apk'
$Apk = Join-Path $Mobile 'dist\Launcher-ROM.apk'
New-Item -ItemType Directory -Force (Split-Path $Apk) | Out-Null
Copy-Item -Force $builtApk $Apk
Info "APK : $Apk"

# ---------- Installation sur le téléphone ----------
Step 'Installation sur le téléphone'
$adb = Join-Path $Sdk 'platform-tools\adb.exe'
cmd /c "`"$adb`" start-server >nul 2>&1"

function PhoneState {
  $lines = & $adb devices | Select-Object -Skip 1 | Where-Object { $_ -match '\S' }
  foreach ($l in $lines) {
    $parts = $l -split '\s+'
    if ($parts[1] -eq 'device') { return @{ serial = $parts[0]; state = 'ok' } }
  }
  if ($lines -match 'unauthorized') { return @{ state = 'unauthorized' } }
  return @{ state = 'none' }
}

Info 'Par câble : branche le téléphone en USB avec le « Débogage USB » activé'
Info '  (Paramètres > À propos du téléphone > appuie 7 fois sur « Numéro de build »,'
Info '   puis Paramètres > Options pour les développeurs > Débogage USB).'
Info 'Sans câble : appuie sur W pour passer par le Wi-Fi.'
$serial = $null
$shown = ''
for ($i = 0; $i -lt 180 -and -not $serial; $i++) {
  $s = PhoneState
  if ($s.state -eq 'ok') { $serial = $s.serial; break }
  if ($s.state -eq 'unauthorized' -and $shown -ne 'unauthorized') {
    Write-Host '    Téléphone détecté : accepte « Autoriser le débogage USB » sur son écran.' -ForegroundColor Yellow
    $shown = 'unauthorized'
  }
  if ([Console]::KeyAvailable) {
    $k = [Console]::ReadKey($true)
    if ($k.Key -eq 'W') { break }
  }
  Start-Sleep -Milliseconds 1000
}

if ($serial) {
  Info "Téléphone : $serial"
  & $adb -s $serial install -r $Apk
  if ($LASTEXITCODE -ne 0) {
    Info 'Échec : si une ancienne version est installée, désinstalle « Launcher ROM » du téléphone puis relance.'
    Fail 'installation sur le téléphone impossible.'
  }
  & $adb -s $serial shell am start -n "$AppId/.MainActivity" | Out-Null
  Write-Host ''
  Write-Host 'C''est installé : Launcher ROM vient de s''ouvrir sur le téléphone.' -ForegroundColor Green
  exit 0
}

Step 'Envoi par le Wi-Fi'
& node (Join-Path $Mobile 'scripts\share-apk.js') $Apk

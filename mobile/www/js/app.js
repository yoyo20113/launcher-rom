// Interface de Launcher ROM pour Android.
(function (root) {
  const { native, store, library, emulators: EMU, covers, nav } = root.LR;
  const { titleKey } = root.LRShared.titlematch;
  const { Launcher } = native;
  const VERSION = '1.0.0';

  // ---------- État ----------
  const DEFAULTS = { folders: [], systemEmu: {}, gameEmu: {}, cores: {}, customEmus: [], onlineCovers: true };
  const S = {
    settings: { ...DEFAULTS, ...store.local.get('settings', {}) },
    favs: new Set(store.local.get('favs', [])),
    history: store.local.get('history', {}), // id de jeu -> { last, count }
    games: [],
    byId: new Map(),
    unknown: 0,
    scannedAt: 0,
    scanning: false,
    installed: new Set(),
    filter: 'all', // all | favs | <console>
    query: '',
    view: 'library',
    sheet: null, // jeu affiché dans la feuille
  };
  const coverCache = new Map(); // id -> { src, fallback } | null

  const saveSettings = () => store.local.set('settings', S.settings);
  const saveFavs = () => store.local.set('favs', [...S.favs]);
  const saveHistory = () => store.local.set('history', S.history);

  // ---------- Outils ----------
  const $ = (id) => document.getElementById(id);
  function h(tag, props = {}, ...children) {
    const el = document.createElement(tag);
    for (const [k, v] of Object.entries(props)) {
      if (v == null || v === false) continue;
      if (k === 'class') el.className = v;
      else if (k === 'style') el.style.cssText = v;
      else if (k.startsWith('on')) el.addEventListener(k.slice(2), v);
      else if (k in el && k !== 'list') el[k] = v;
      else el.setAttribute(k, v);
    }
    for (const c of children.flat()) if (c != null && c !== false) el.append(c.nodeType ? c : String(c));
    return el;
  }
  const sysOf = (id) => library.byId[id] || { id, name: id, color: '#444' };
  const fmtSize = (n) => (n >= 1073741824 ? `${(n / 1073741824).toFixed(1)} Go` : n >= 1048576 ? `${Math.round(n / 1048576)} Mo` : `${Math.max(1, Math.round(n / 1024))} Ko`);
  function ago(t) {
    const d = Math.floor((Date.now() - t) / 864e5);
    if (d <= 0) return "aujourd'hui";
    if (d === 1) return 'hier';
    if (d < 30) return `il y a ${d} jours`;
    return new Date(t).toLocaleDateString('fr-FR');
  }
  const searchKey = (s) => titleKey(s).replace(/ /g, '');

  let toastTimer = null;
  function toast(text, action) {
    $('toast-text').textContent = text;
    const btn = $('toast-action');
    btn.classList.toggle('hidden', !action);
    btn.onclick = null;
    if (action) {
      btn.textContent = action.label;
      btn.onclick = () => { hideToast(); action.run(); };
    }
    $('toast').classList.remove('hidden');
    clearTimeout(toastTimer);
    toastTimer = setTimeout(hideToast, action ? 7000 : 3500);
  }
  const hideToast = () => $('toast').classList.add('hidden');

  // ---------- Émulateurs installés ----------
  async function refreshInstalled() {
    const pkgs = [...EMU.allPackages(), ...S.settings.customEmus.flatMap((c) => c.packages)];
    try {
      const { installed } = await Launcher.installed({ packages: pkgs });
      S.installed = new Set(installed);
    } catch {
      S.installed = new Set();
    }
  }
  const isInstalled = (p) => p.generic || !!EMU.installedPackage(p, S.installed);

  // ---------- Dossiers et scan ----------
  async function checkFolders() {
    try {
      const { folders } = await Launcher.folders();
      const ok = new Set(folders.map((f) => f.uri));
      for (const f of S.settings.folders) f.lost = !ok.has(f.uri);
    } catch { /* garde l'état connu */ }
  }

  async function addFolder() {
    let res;
    try {
      res = await Launcher.pickFolder();
    } catch (e) {
      toast(e.message || 'Dossier non ajouté');
      return;
    }
    if (!res || res.cancelled || !res.uri) return;
    const existing = S.settings.folders.find((f) => f.uri === res.uri);
    if (existing) existing.lost = false;
    else S.settings.folders.push({ uri: res.uri, name: res.name || 'Dossier', system: 'auto' });
    saveSettings();
    renderFolders();
    await scan();
  }

  async function removeFolder(uri) {
    S.settings.folders = S.settings.folders.filter((f) => f.uri !== uri);
    saveSettings();
    try { await Launcher.releaseFolder({ uri }); } catch { /* déjà perdu */ }
    renderFolders();
    await scan();
  }

  async function scan() {
    if (S.scanning) return;
    S.scanning = true;
    $('scan-info').textContent = 'Recherche des jeux…';
    const files = [];
    const lost = [];
    let truncated = false;
    for (const f of S.settings.folders) {
      try {
        const res = await Launcher.scan({ uri: f.uri, maxDepth: 6 });
        f.lost = false;
        truncated ||= res.truncated;
        for (const file of res.files) files.push({ ...file, folder: f.uri });
      } catch (e) {
        f.lost = true;
        lost.push(f.name);
      }
    }
    const forced = Object.fromEntries(S.settings.folders.map((f) => [f.uri, f.system || 'auto']));
    const { games, unknown } = library.buildLibrary(files, forced);
    setGames(games);
    S.unknown = unknown;
    S.scannedAt = Date.now();
    S.scanning = false;
    saveSettings();
    await store.big.set('library', { games, unknown, at: S.scannedAt });
    renderLibrary();
    renderFolders();
    renderSystemEmus();
    if (lost.length) toast(`Accès perdu à ${lost.join(', ')} : ajoute ce dossier à nouveau dans les réglages.`);
    else if (truncated) toast('Dossier très gros : seuls les 60 000 premiers fichiers ont été lus.');
  }

  // ---------- Bibliothèque ----------
  function setGames(games) {
    S.games = games;
    S.byId = new Map(games.map((g) => [g.id, g]));
  }

  function visibleGames() {
    let list = S.games;
    if (S.filter === 'favs') list = list.filter((g) => S.favs.has(g.id));
    else if (S.filter !== 'all') list = list.filter((g) => g.system === S.filter);
    if (S.query) {
      const q = searchKey(S.query);
      const raw = S.query.toLowerCase();
      list = list.filter((g) => searchKey(g.name).includes(q) || g.file.toLowerCase().includes(raw));
    }
    return list;
  }

  function renderChips() {
    const counts = new Map();
    for (const g of S.games) counts.set(g.system, (counts.get(g.system) || 0) + 1);
    const favCount = S.games.filter((g) => S.favs.has(g.id)).length;
    if (S.filter === 'favs' && !favCount) S.filter = 'all';
    if (!['all', 'favs'].includes(S.filter) && !counts.has(S.filter)) S.filter = 'all';
    const chip = (id, label, count, color) => h('button', {
      class: `chip${S.filter === id ? ' active' : ''}`, 'data-filter': id,
      onclick: () => setFilter(id),
    }, color && h('span', { class: 'swatch', style: `background:${color}` }), label, count != null && h('span', { class: 'count' }, count));
    const chips = [chip('all', 'Tous', S.games.length)];
    if (favCount) chips.push(chip('favs', '★ Favoris', favCount));
    for (const s of library.SYSTEMS) if (counts.has(s.id)) chips.push(chip(s.id, s.name, counts.get(s.id), s.color));
    $('chips').replaceChildren(...chips);
    $('chips').classList.toggle('hidden', !S.games.length);
  }

  function setFilter(id) {
    S.filter = id;
    renderLibrary();
    const active = $('chips').querySelector('.chip.active');
    active?.scrollIntoView({ inline: 'center', block: 'nearest', behavior: 'smooth' });
    root.scrollTo({ top: 0 });
  }

  function cycleFilter(dir) {
    const ids = [...$('chips').querySelectorAll('.chip')].map((c) => c.dataset.filter);
    if (!ids.length) return;
    const i = ids.indexOf(S.filter);
    setFilter(ids[(i + dir + ids.length) % ids.length]);
  }

  // Jaquettes chargées quand la carte approche de l'écran
  const io = 'IntersectionObserver' in root ? new IntersectionObserver((entries) => {
    for (const e of entries) {
      if (!e.isIntersecting) continue;
      io.unobserve(e.target);
      loadCover(e.target);
    }
  }, { rootMargin: '400px 0px' }) : null;

  async function loadCover(coverEl) {
    const g = S.byId.get(coverEl.dataset.id) || S.sheet;
    if (!g) return;
    let c = coverCache.get(g.id);
    if (c === undefined) {
      c = await covers.find(g, { online: S.settings.onlineCovers }).catch(() => undefined);
      if (c === undefined) return; // liste indisponible pour l'instant : réessayé au prochain affichage
      coverCache.set(g.id, c);
    }
    if (!c) return;
    const img = coverEl.querySelector('img');
    img.onload = () => img.classList.add('loaded');
    img.onerror = () => {
      if (c.fallback && img.src !== c.fallback) img.src = c.fallback;
      else { coverCache.set(g.id, null); img.remove(); }
    };
    img.src = c.src;
  }

  function coverEl(g) {
    const s = sysOf(g.system);
    const el = h('div', { class: 'cover', 'data-id': g.id, style: `background:linear-gradient(160deg, ${s.color}, #11131a)` },
      h('div', { class: 'placeholder' }, h('span', { class: 'ph-sys' }, s.name), h('span', { class: 'ph-name' }, g.name)),
      h('img', { alt: '', decoding: 'async', referrerPolicy: 'no-referrer' }),
      S.favs.has(g.id) && h('span', { class: 'fav' }, '★'));
    if (io) io.observe(el); else loadCover(el);
    return el;
  }

  function card(g) {
    const s = sysOf(g.system);
    let longPress = false;
    return h('div', {
      class: 'card', tabindex: '0', role: 'button', 'data-id': g.id, 'aria-label': `${g.name}, ${s.name}`,
      onclick: () => { if (!longPress) openSheet(g); longPress = false; },
      // Appui long : favori
      oncontextmenu: (e) => { e.preventDefault(); longPress = true; toggleFav(g); setTimeout(() => { longPress = false; }, 400); },
    }, coverEl(g), h('div', { class: 'title' }, g.name), h('div', { class: 'meta' }, h('span', { class: 'swatch', style: `background:${s.color}` }), s.name));
  }

  function renderContinue() {
    const show = S.filter === 'all' && !S.query;
    const recent = Object.entries(S.history).filter(([id]) => S.byId.has(id)).sort((a, b) => b[1].last - a[1].last).slice(0, 12).map(([id]) => S.byId.get(id));
    $('continue').classList.toggle('hidden', !show || !recent.length);
    if (show && recent.length) $('continue-row').replaceChildren(...recent.map(card));
  }

  let renderToken = 0;
  function renderGrid() {
    const list = visibleGames();
    const grid = $('grid');
    grid.replaceChildren();
    const token = ++renderToken;
    // Par paquets : l'écran s'affiche tout de suite, même avec des milliers de jeux
    let i = 0;
    const step = () => {
      if (token !== renderToken) return;
      const frag = document.createDocumentFragment();
      for (const end = Math.min(i + 120, list.length); i < end; i++) frag.append(card(list[i]));
      grid.append(frag);
      if (i < list.length) requestAnimationFrame(step);
    };
    step();

    const empty = !list.length && !S.scanning;
    $('empty').classList.toggle('hidden', !empty);
    if (empty) {
      const noFolders = !S.settings.folders.length;
      $('empty-title').textContent = noFolders ? "Aucun jeu pour l'instant" : S.query ? 'Aucun jeu ne correspond' : 'Aucun jeu trouvé';
      $('empty-text').textContent = noFolders
        ? 'Choisis le dossier où sont rangées tes ROMs : le launcher trouve les jeux, leurs jaquettes et le bon émulateur.'
        : S.query ? `Rien pour « ${S.query} ».` : 'Range tes ROMs par console (ROMs/SNES, ROMs/PS2…) ou impose la console du dossier dans les réglages.';
      $('btn-empty-add').classList.toggle('hidden', !noFolders);
    }
  }

  function renderScanInfo() {
    if (S.scanning) return;
    const parts = [];
    if (S.games.length) parts.push(`${S.games.length} jeu${S.games.length > 1 ? 'x' : ''}`);
    if (S.unknown) parts.push(`${S.unknown} fichier${S.unknown > 1 ? 's' : ''} non reconnu${S.unknown > 1 ? 's' : ''}`);
    if (S.scannedAt) parts.push(`scan ${ago(S.scannedAt)}`);
    $('scan-info').textContent = parts.join(' · ');
  }

  function renderLibrary() {
    renderChips();
    renderContinue();
    renderGrid();
    renderScanInfo();
  }

  function toggleFav(g) {
    if (S.favs.has(g.id)) S.favs.delete(g.id); else S.favs.add(g.id);
    saveFavs();
    toast(S.favs.has(g.id) ? `★ ${g.name} ajouté aux favoris` : `${g.name} retiré des favoris`);
    document.querySelectorAll(`.cover[data-id="${CSS.escape(g.id)}"]`).forEach((c) => {
      c.querySelector('.fav')?.remove();
      if (S.favs.has(g.id)) c.append(h('span', { class: 'fav' }, '★'));
    });
    if (S.sheet === g) $('sheet-fav').textContent = S.favs.has(g.id) ? '★ Favori' : '☆ Favori';
    renderChips();
  }

  // ---------- Page d'un jeu ----------
  function emuOptions(system, selected, autoLabel) {
    const custom = S.settings.customEmus;
    const opts = [h('option', { value: '' }, autoLabel)];
    for (const p of EMU.profilesFor(system, S.installed, custom)) {
      opts.push(h('option', { value: p.id, selected: p.id === selected }, `${p.name}${isInstalled(p) ? ' ✓' : ' (non installé)'}`));
    }
    opts.push(h('option', { value: EMU.GENERIC.id, selected: selected === EMU.GENERIC.id }, EMU.GENERIC.name));
    return opts;
  }

  function sheetNote(g) {
    const p = EMU.resolveProfile({ system: g.system, gameId: g.id }, S.settings, S.installed);
    let note = p.generic ? 'Android te demandera avec quelle app ouvrir le jeu.' : !isInstalled(p) ? `${p.name} n'est pas installé.` : p.note || '';
    if (p.id === 'retroarch') note = `Cœur : ${EMU.coreFor(g.system, S.settings)}. ${note}`;
    $('sheet-emu-note').textContent = note;
  }

  function openSheet(g) {
    S.sheet = g;
    const s = sysOf(g.system);
    $('sheet-cover').replaceChildren(coverEl(g));
    $('sheet-sys').replaceChildren(h('span', { class: 'swatch-lg', style: `background:${s.color}` }), s.name);
    $('sheet-title').textContent = g.name;
    $('sheet-file').textContent = g.file;
    const hist = S.history[g.id];
    $('sheet-stats').textContent = [fmtSize(g.size), hist ? `joué ${hist.count} fois, dernière partie ${ago(hist.last)}` : 'jamais lancé'].join(' · ');
    $('sheet-fav').textContent = S.favs.has(g.id) ? '★ Favori' : '☆ Favori';
    const sysProfile = EMU.resolveProfile({ system: g.system }, { ...S.settings, gameEmu: {} }, S.installed);
    $('sheet-emu').replaceChildren(...emuOptions(g.system, S.settings.gameEmu[g.id] || '', `Comme la console (${sysProfile.name})`));
    sheetNote(g);
    $('sheet').classList.remove('hidden');
    $('sheet-backdrop').classList.remove('hidden');
    $('sheet-play').focus({ preventScroll: true });
  }

  function closeSheet() {
    if (!S.sheet) return false;
    const id = S.sheet.id;
    S.sheet = null;
    $('sheet').classList.add('hidden');
    $('sheet-backdrop').classList.add('hidden');
    document.querySelector(`#grid .card[data-id="${CSS.escape(id)}"]`)?.focus({ preventScroll: true });
    return true;
  }

  // ---------- Lancement ----------
  async function launch(g, profile) {
    const p = profile || EMU.resolveProfile({ system: g.system, gameId: g.id }, S.settings, S.installed);
    const openWith = { label: 'Ouvrir avec…', run: () => launch(g, EMU.GENERIC) };
    if (!isInstalled(p)) {
      toast(`${p.name} n'est pas installé sur ce téléphone.`, p.store ? { label: 'Obtenir', run: () => Launcher.openUrl({ url: p.store }) } : openWith);
      return;
    }
    let intent;
    try {
      intent = EMU.buildIntent(p, g, { installed: S.installed, settings: S.settings });
    } catch (e) {
      toast(e.message, p.generic ? null : openWith);
      return;
    }
    document.querySelectorAll(`.card[data-id="${CSS.escape(g.id)}"]`).forEach((c) => {
      c.classList.remove('launching');
      void c.offsetWidth;
      c.classList.add('launching');
    });
    try {
      await Launcher.launch(intent);
      const h0 = S.history[g.id] || { count: 0 };
      S.history[g.id] = { last: Date.now(), count: h0.count + 1 };
      saveHistory();
      if (!native.isNative) toast(`Démo : ${g.name} serait lancé avec ${p.name}.`);
      setTimeout(renderContinue, 600);
    } catch (e) {
      const code = e.code || '';
      toast(e.message || 'Lancement impossible', p.generic ? null : code === 'APP_NOT_FOUND' || code === 'LAUNCH_FAILED' ? openWith : null);
    }
  }

  // ---------- Émulateurs ----------
  function renderEmuList() {
    const list = [...EMU.PROFILES].sort((a, b) => Number(isInstalled(b)) - Number(isInstalled(a)));
    $('emu-list').replaceChildren(...list.map((p) => {
      const ok = isInstalled(p);
      const pkg = EMU.installedPackage(p, S.installed);
      return h('div', { class: 'emu' },
        h('div', { class: 'emu-head' }, h('span', { class: 'name' }, p.name), h('span', { class: `badge${ok ? ' ok' : ''}` }, ok ? 'Installé' : 'Absent')),
        h('p', { class: 'emu-systems' }, p.systems.map((id) => sysOf(id).name).join(' · ')),
        p.note && h('p', { class: 'emu-note' }, p.note),
        h('div', { class: 'actions' },
          ok && h('button', { class: 'btn small', onclick: () => Launcher.openApp({ package: pkg }).catch((e) => toast(e.message)) }, 'Ouvrir'),
          !ok && p.store && h('button', { class: 'btn small primary', onclick: () => Launcher.openUrl({ url: p.store }) }, 'Obtenir'),
          !ok && !p.store && h('span', { class: 'hint' }, 'À installer toi-même')));
    }));
  }

  function renderSystemEmus() {
    const counts = new Map();
    for (const g of S.games) counts.set(g.system, (counts.get(g.system) || 0) + 1);
    const systems = counts.size ? library.SYSTEMS.filter((s) => counts.has(s.id)) : library.SYSTEMS;
    $('system-emus').replaceChildren(...systems.map((s) => {
      const auto = EMU.resolveProfile({ system: s.id }, { ...S.settings, systemEmu: {}, gameEmu: {} }, S.installed);
      const current = EMU.resolveProfile({ system: s.id }, { ...S.settings, gameEmu: {} }, S.installed);
      const select = h('select', {
        'aria-label': `Émulateur ${s.name}`,
        onchange: (e) => {
          if (e.target.value) S.settings.systemEmu[s.id] = e.target.value; else delete S.settings.systemEmu[s.id];
          saveSettings();
          renderSystemEmus();
        },
      }, ...emuOptions(s.id, S.settings.systemEmu[s.id] || '', `Auto (${auto.name})`));
      const row = h('div', { class: 'row sys-row' },
        h('span', { class: 'swatch-lg', style: `background:${s.color}` }),
        h('div', { class: 'grow' }, h('div', { class: 'name' }, s.name), h('div', { class: 'sub' }, counts.get(s.id) ? `${counts.get(s.id)} jeu${counts.get(s.id) > 1 ? 'x' : ''}` : '')),
        select);
      const cores = EMU.RETROARCH_CORES[s.id];
      if (current.id === 'retroarch' && cores) {
        const cur = EMU.coreFor(s.id, S.settings);
        row.append(h('select', {
          class: 'core', 'aria-label': `Cœur RetroArch ${s.name}`,
          onchange: (e) => { S.settings.cores[s.id] = e.target.value; saveSettings(); },
        }, ...cores.map((c) => h('option', { value: c, selected: c === cur }, `Cœur RetroArch : ${c}`))));
      }
      return row;
    }));
  }

  function renderCustomEmus() {
    $('custom-list').replaceChildren(...S.settings.customEmus.map((c) => h('div', { class: 'row' },
      h('div', { class: 'grow' }, h('div', { class: 'name' }, c.name), h('div', { class: 'sub' }, `${c.packages[0]}${isInstalled(c) ? ' ✓' : ' (non installé)'}${c.systems.length ? ` · ${c.systems.map((x) => sysOf(x).name).join(', ')}` : ''}`)),
      h('button', {
        class: 'btn small danger',
        onclick: () => {
          S.settings.customEmus = S.settings.customEmus.filter((x) => x.id !== c.id);
          for (const map of [S.settings.systemEmu, S.settings.gameEmu]) for (const k of Object.keys(map)) if (map[k] === c.id) delete map[k];
          saveSettings();
          renderEmus();
        },
      }, 'Retirer'))));
  }

  function renderEmus() {
    renderEmuList();
    renderSystemEmus();
    renderCustomEmus();
  }

  // ---------- Réglages ----------
  function renderFolders() {
    $('folder-list').replaceChildren(...S.settings.folders.map((f) => {
      const n = S.games.filter((g) => g.folder === f.uri).length;
      const path = EMU.docPath(decodeURIComponent((f.uri.split('/tree/')[1] || '').split('/')[0]));
      const select = h('select', {
        class: 'core', 'aria-label': `Console du dossier ${f.name}`,
        onchange: (e) => { f.system = e.target.value; saveSettings(); scan(); },
      }, h('option', { value: 'auto' }, 'Console : auto'), ...library.SYSTEMS.map((s) => h('option', { value: s.id, selected: f.system === s.id }, s.name)));
      return h('div', { class: 'row sys-row' },
        h('div', { class: 'grow' },
          h('div', { class: 'name' }, f.name),
          f.lost ? h('div', { class: 'sub warn' }, 'Accès perdu : retire ce dossier puis ajoute-le à nouveau.') : h('div', { class: 'sub' }, `${n} jeu${n > 1 ? 'x' : ''}${path ? ` · ${path}` : ''}`)),
        h('button', { class: 'btn small danger', onclick: () => removeFolder(f.uri) }, 'Retirer'),
        select);
    }));
    if (!S.settings.folders.length) $('folder-list').replaceChildren(h('p', { class: 'hint' }, 'Aucun dossier pour le moment.'));
  }

  function renderSettings() {
    renderFolders();
    $('opt-online').checked = !!S.settings.onlineCovers;
    const err = covers.lastError();
    $('cover-error').textContent = err || '';
    $('cover-error').classList.toggle('hidden', !err);
    $('app-version').textContent = VERSION;
    $('demo-note').textContent = native.isNative ? '' : "Mode démo : l'app tourne dans un navigateur, les dossiers et les lancements sont simulés.";
  }

  // ---------- Vues ----------
  const TITLES = { library: 'Launcher ROM', emus: 'Émulateurs', settings: 'Réglages' };
  function showView(v) {
    S.view = v;
    for (const id of Object.keys(TITLES)) $(`view-${id}`).classList.toggle('hidden', id !== v);
    document.querySelectorAll('.tab').forEach((t) => t.classList.toggle('active', t.dataset.view === v));
    $('view-title').textContent = TITLES[v];
    $('btn-search').classList.toggle('hidden', v !== 'library');
    $('btn-random').classList.toggle('hidden', v !== 'library');
    if (v !== 'library') closeSearch();
    if (v === 'emus') renderEmus();
    if (v === 'settings') renderSettings();
    root.scrollTo({ top: 0 });
  }

  function openSearch() {
    $('searchbar').classList.remove('hidden');
    document.body.classList.add('searching');
    $('search').focus();
  }
  function closeSearch() {
    if ($('searchbar').classList.contains('hidden')) return false;
    $('searchbar').classList.add('hidden');
    document.body.classList.remove('searching');
    if (S.query) { S.query = ''; $('search').value = ''; renderLibrary(); }
    return true;
  }

  function back() {
    if (closeSheet()) return true;
    if (closeSearch()) return true;
    if (S.view !== 'library') { showView('library'); return true; }
    if (S.filter !== 'all') { setFilter('all'); return true; }
    return false;
  }

  // ---------- Événements ----------
  function bind() {
    document.querySelectorAll('.tab').forEach((t) => t.addEventListener('click', () => showView(t.dataset.view)));
    $('btn-search').addEventListener('click', openSearch);
    $('search-close').addEventListener('click', closeSearch);
    let searchTimer = null;
    $('search').addEventListener('input', (e) => {
      clearTimeout(searchTimer);
      searchTimer = setTimeout(() => { S.query = e.target.value.trim(); renderLibrary(); }, 120);
    });
    $('search').addEventListener('keydown', (e) => { if (e.key === 'Enter') { e.target.blur(); $('grid').querySelector('.card')?.focus(); } });
    $('btn-random').addEventListener('click', () => {
      const list = visibleGames();
      if (list.length) openSheet(list[Math.floor(Math.random() * list.length)]);
    });
    $('btn-empty-add').addEventListener('click', addFolder);
    $('btn-add-folder').addEventListener('click', addFolder);
    $('btn-rescan').addEventListener('click', () => { if (!S.settings.folders.length) toast("Ajoute d'abord un dossier de ROMs."); else scan(); });

    $('sheet-backdrop').addEventListener('click', closeSheet);
    $('sheet-play').addEventListener('click', () => S.sheet && launch(S.sheet));
    $('sheet-open-with').addEventListener('click', () => S.sheet && launch(S.sheet, EMU.GENERIC));
    $('sheet-fav').addEventListener('click', () => S.sheet && toggleFav(S.sheet));
    $('sheet-emu').addEventListener('change', (e) => {
      const g = S.sheet;
      if (!g) return;
      if (e.target.value) S.settings.gameEmu[g.id] = e.target.value; else delete S.settings.gameEmu[g.id];
      saveSettings();
      sheetNote(g);
    });
    // Glisser la feuille vers le bas pour la fermer
    let startY = null;
    $('sheet').addEventListener('touchstart', (e) => { startY = $('sheet').scrollTop <= 0 ? e.touches[0].clientY : null; }, { passive: true });
    $('sheet').addEventListener('touchend', (e) => {
      if (startY != null && e.changedTouches[0].clientY - startY > 90) closeSheet();
      startY = null;
    });

    $('opt-online').addEventListener('change', (e) => {
      S.settings.onlineCovers = e.target.checked;
      saveSettings();
      coverCache.clear();
      renderLibrary();
    });
    $('btn-clear-covers').addEventListener('click', async () => {
      await covers.clear();
      coverCache.clear();
      renderLibrary();
      toast('Cache des jaquettes vidé.');
    });
    $('btn-clear-history').addEventListener('click', () => { S.history = {}; saveHistory(); renderLibrary(); toast('Historique effacé.'); });
    $('btn-clear-favs').addEventListener('click', () => { S.favs.clear(); saveFavs(); renderLibrary(); toast('Favoris retirés.'); });

    const form = $('custom-form');
    form.mode.addEventListener('change', () => form.querySelector('.extra-only').classList.toggle('hidden', form.mode.value !== 'extra'));
    $('custom-system').replaceChildren(h('option', { value: '' }, 'Toutes les consoles'), ...library.SYSTEMS.map((s) => h('option', { value: s.id }, s.name)));
    form.addEventListener('submit', async (e) => {
      e.preventDefault();
      const pkg = form.pkg.value.trim();
      if (!/^[a-zA-Z][\w]*(\.[a-zA-Z_][\w]*)+$/.test(pkg)) { toast('Nom de paquet invalide (ex : org.exemple.emu).'); return; }
      if (form.mode.value === 'extra' && !form.extraKey.value.trim()) { toast('Indique le nom du paramètre.'); return; }
      const profile = EMU.customProfile({
        id: `custom-${Date.now()}`, name: form.name.value.trim(), pkg, activity: form.activity.value.trim(),
        mode: form.mode.value, extraKey: form.extraKey.value.trim(), value: form.value.value,
        systems: form.system.value ? [form.system.value] : [],
      });
      S.settings.customEmus.push(profile);
      saveSettings();
      form.reset();
      form.querySelector('.extra-only').classList.add('hidden');
      await refreshInstalled();
      renderEmus();
      toast(`${profile.name} ajouté. Choisis-le pour une console ci-dessus.`);
    });

    nav.on('back', back);
    nav.on('shoulder', (dir) => { if (S.view === 'library' && !S.sheet) cycleFilter(dir); });
    nav.on('fav', () => {
      if (S.sheet) return toggleFav(S.sheet);
      const id = document.activeElement?.closest?.('.card')?.dataset.id;
      const g = id && S.byId.get(id);
      if (g) toggleFav(g);
    });
    native.onBack(back);
    native.onResume(async () => {
      await refreshInstalled();
      if (S.view === 'emus') renderEmus();
      if (S.sheet) sheetNote(S.sheet);
    });
  }

  // ---------- Démarrage ----------
  async function init() {
    bind();
    const saved = await store.big.get('library');
    if (saved) {
      setGames(saved.games || []);
      S.unknown = saved.unknown || 0;
      S.scannedAt = saved.at || 0;
    }
    renderLibrary();
    await Promise.all([refreshInstalled(), checkFolders()]);
    // Démo navigateur : un faux dossier pour voir l'interface remplie
    if (!native.isNative && !S.settings.folders.length) {
      S.settings.folders.push({ uri: 'demo://ROMs', name: 'ROMs (démo)', system: 'auto' });
    }
    if (S.settings.folders.length && (!saved || Date.now() - S.scannedAt > 6 * 3600e3)) await scan();
    else renderLibrary();
  }

  init();
})(window);

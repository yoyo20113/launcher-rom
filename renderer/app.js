/* global api */
const $ = (sel) => document.querySelector(sel);
const el = (tag, props = {}, ...children) => {
  const n = document.createElement(tag);
  for (const [k, v] of Object.entries(props)) {
    if (k === 'class') n.className = v;
    else if (k === 'style') n.style.cssText = v;
    else if (k.startsWith('on')) n.addEventListener(k.slice(2), v);
    else if (v !== undefined && v !== null && v !== false) n.setAttribute(k, v === true ? '' : v);
  }
  for (const c of children.flat()) if (c != null) n.append(c);
  return n;
};

const state = {
  config: null,
  systems: [],
  sysById: {},
  games: [],
  filter: 'all', // 'all' | 'recent' | id de console
  search: '',
  sort: 'name',
  statusFilter: '', // '' | 'todo' | 'playing' | 'done' | 'dropped' | 'none'
  visible: [],
  selected: 0,
  launching: false,
  view: 'library', // 'library' | 'game' | 'decrypt' | 'extras' | 'shop' (les réglages s'ouvrent par-dessus)
  gamePath: null, // jeu affiché en grand (vue 'game')
  tab: 'general',
};

// ---------- Toasts ----------
function toast(msg, type = 'info', ms = 4000) {
  const t = el('div', { class: `toast ${type}` }, msg);
  $('#toasts').append(t);
  setTimeout(() => t.remove(), type === 'error' ? ms * 2 : ms);
}

// ---------- Bibliothèque ----------
async function rescan(silent = false) {
  const { games, unknown, missingFolders } = await api.scan();
  state.rawGames = games.map((g) => ({ ...g, origName: g.name, origCover: g.cover }));
  decorateGames();
  const parts = [`${games.length} jeu${games.length > 1 ? 'x' : ''}`];
  if (missingFolders.length) parts.push(`dossier(s) introuvable(s) : ${missingFolders.join(', ')}`);
  state.scanParts = parts;
  renderScanInfo();
  if (unknown.length) console.info('Fichiers non reconnus :', unknown);
  if (!silent) toast(`Scan terminé : ${parts.join(' · ')}`, 'ok');
  renderNav();
  renderGrid();
  if (state.view === 'game') renderGamePage();
}

/** Ligne sous la barre de recherche : nombre de jeux, et identification en cours en tâche de fond. */
function renderScanInfo() {
  const parts = [...(state.scanParts || [])];
  const p = state.identifyProgress;
  if (p && p.total) parts.push(`identification des jeux… ${Math.min(p.done, p.total)}/${p.total}`);
  $('#scan-info').textContent = state.config.romFolders.length ? parts.join(' · ') : '';
}
api.onIdentifyProgress((p) => { state.identifyProgress = p; renderScanInfo(); });
// De nouveaux jeux ont été reconnus : on rescanne sans bruit (le cache rend ça instantané)
api.onIdentified(() => rescan(true));

// ---------- Identification (nom officiel) ----------
const IDENT = {
  crc: ['✓', 'Reconnu par son empreinte', 'Le contenu du fichier correspond exactement à ce jeu dans les listes officielles (No-Intro / Redump).'],
  serial: ['✓', 'Reconnu par son code de jeu', "Le code lu dans l'en-tête de la ROM correspond à ce jeu dans les listes officielles."],
  id: ['✓', 'Reconnu par son identifiant', "L'identifiant du jeu (id de titre, nom court d'arcade) correspond à ce jeu."],
  name: ['✓', 'Nom officiel', 'Le nom du fichier correspond exactement à un titre officiel.'],
  manual: ['✓', 'Choisi par toi', 'Tu as choisi ce jeu à la main.'],
  guess: ['≈', 'À vérifier', 'Seul le nom du fichier ressemble à un titre officiel : vérifie que c’est le bon jeu.'],
  none: ['?', 'Non reconnu', 'Ce fichier ne correspond à aucun jeu des listes officielles (hack, traduction, homebrew…).'],
};
const identKind = (g) => (!g.ident ? null : g.ident.by || 'none');

/** Pastille sous le titre du jeu : avec quelle certitude il est reconnu. Un clic ouvre la correction. */
function identBadge(g) {
  const kind = identKind(g);
  if (!kind) return null;
  const [ico, label, help] = kind === 'manual' && !g.ident.title
    ? ['✎', 'Nom du fichier gardé', 'Tu as indiqué que ce fichier n’est dans aucune liste officielle.']
    : IDENT[kind];
  const official = g.ident.title ? `\nTitre officiel : ${g.ident.title}` : '';
  const sure = !['guess', 'none'].includes(kind);
  return el('button', {
    class: `gp-ident ${sure ? 'sure' : kind}`,
    title: `${help}${official}\nClique pour corriger.`,
    onclick: () => fixIdentity(g),
  }, el('span', { class: 'ico' }, ico), label, kind === 'guess' && g.ident.title ? el('span', { class: 'guess' }, ` : ${cleanTitle(g.ident.title)} ?`) : null);
}
// Même nettoyage que le scan : sans (USA), [!], article remis devant
const cleanTitle = (t) => String(t).replace(/\s*[\(\[][^\)\]]*[\)\]]/g, '').replace(/^(.+?),\s*(The|A|An|Le|La|Les)(\s+-\s+.+)?$/i, '$2 $1$3').replace(/\s+/g, ' ').trim();

/** « Ce n'est pas le bon jeu ? » : recherche dans la liste officielle de la console, puis choix. */
function fixIdentity(game) {
  const modal = $('#ident-modal');
  const input = $('#ident-input');
  const list = $('#ident-results');
  const kind = identKind(game);
  $('#ident-current').textContent = game.ident?.title
    ? `${kind === 'guess' ? 'Proposition actuelle' : 'Reconnu comme'} : ${game.ident.title}`
    : 'Ce jeu n’est pas reconnu pour l’instant.';
  const close = () => { modal.classList.add('hidden'); document.removeEventListener('keydown', onKey, true); };
  const choose = async (title, msg) => {
    close();
    applyConfig(await api.chooseTitle(game.path, title));
    await rescan(true);
    toast(msg, 'ok');
  };
  const show = (titles) => list.replaceChildren(...(titles.length
    ? titles.map((t) => el('button', { class: 'ident-item', onclick: () => choose(t, `« ${cleanTitle(t)} » retenu pour ce fichier`) },
      el('span', {}, cleanTitle(t)), cleanTitle(t) !== t ? el('small', {}, t) : null))
    : [el('div', { class: 'muted ident-empty' }, input.value.trim() ? 'Aucun titre trouvé. Essaie avec moins de mots.' : 'Tape le nom du jeu.')]));
  let seq = 0;
  const search = async () => {
    const q = input.value.trim();
    const n = ++seq;
    const titles = q ? await api.searchTitles(game.system, q) : (game.ident?.title ? [game.ident.title] : []);
    if (n === seq) show(titles);
  };
  input.value = '';
  input.oninput = () => { clearTimeout(input._t); input._t = setTimeout(search, 150); };
  $('#ident-none').onclick = () => choose('', 'Ce fichier gardera son propre nom');
  $('#ident-auto').classList.toggle('hidden', kind !== 'manual');
  $('#ident-auto').onclick = () => choose(null, 'Détection automatique rétablie');
  $('#ident-cancel').onclick = close;
  // Échap ferme la fenêtre sans quitter la page du jeu
  const onKey = (e) => { if (e.key === 'Escape') { e.stopImmediatePropagation(); e.preventDefault(); close(); } };
  document.addEventListener('keydown', onKey, true);
  modal.classList.remove('hidden');
  search();
  input.focus();
}

/** Applique les noms et images personnalisés (clic droit) puis retrie par nom. */
function decorateGames() {
  const ov = state.config.overrides || {};
  for (const g of state.rawGames) {
    g.name = ov[g.path]?.name || g.origName;
    g.cover = ov[g.path]?.cover || g.origCover;
  }
  // Un jeu présent en plusieurs versions (USA / Europe, .iso / .chd…) n'a qu'une carte : la première version,
  // choisie toujours la même pour que favoris, notes et collections ne bougent pas. Le lancement demande laquelle.
  const groups = new Map();
  for (const g of state.rawGames) {
    g.versions = undefined;
    if (g.group) groups.set(g.group, [...(groups.get(g.group) || []), g]);
  }
  const hidden = new Set();
  for (const list of groups.values()) {
    list.sort((a, b) => a.path.localeCompare(b.path));
    for (const v of list) v.versions = list;
    const rep = list[0];
    if (!ov[rep.path]?.name) rep.name = rep.groupTitle || rep.name;
    rep.cover ||= list.find((v) => v.cover)?.cover;
    list.slice(1).forEach((v) => hidden.add(v));
  }
  state.games = state.rawGames.filter((g) => !hidden.has(g));
  state.games.sort((a, b) => a.name.localeCompare(b.name, 'fr', { sensitivity: 'base' }));
}

/** Après une modification (nom, image) : met à jour la config et réaffiche la grille. */
function applyConfig(config) {
  state.config = config;
  decorateGames();
  renderNav();
  renderGrid();
  if (state.view === 'game') renderGamePage();
}

const versionsOf = (g) => g.versions || [g];
const isFav = (g) => versionsOf(g).some((v) => state.config.favorites?.[v.path]);

// Statut et note d'un jeu (config.gameState), collections (config.collections : nom -> chemins)
const STATUS = { todo: ['📌', 'À jouer'], playing: ['▶', 'En cours'], done: ['✅', 'Terminé'], dropped: ['🚫', 'Abandonné'] };
const gameState = (g) => {
  for (const v of versionsOf(g)) if (state.config.gameState?.[v.path]) return state.config.gameState[v.path];
  return {};
};
const collections = () => state.config.collections || {};
const COL = 'col:';
const collectionOf = (filter) => (filter.startsWith(COL) ? filter.slice(COL.length) : null);
const inCollection = (g, name) => versionsOf(g).some((v) => collections()[name]?.includes(v.path));

/** Parties du jeu, toutes versions confondues. */
function stats(g) {
  const all = versionsOf(g).map((v) => state.config.stats[v.path]).filter(Boolean);
  if (all.length < 2) return all[0] || { plays: 0, last: 0 };
  return { plays: all.reduce((t, s) => t + (s.plays || 0), 0), last: Math.max(...all.map((s) => s.last || 0)), time: all.reduce((t, s) => t + (s.time || 0), 0) };
}

function computeVisible() {
  const q = state.search.trim().toLowerCase();
  let list = state.games;
  if (state.filter === 'recent') list = list.filter((g) => stats(g).last);
  else if (state.filter === 'favorites') list = list.filter(isFav);
  else if (collectionOf(state.filter) !== null) list = list.filter((g) => inCollection(g, collectionOf(state.filter)));
  else if (state.filter !== 'all') list = list.filter((g) => g.system === state.filter);
  if (state.statusFilter === 'unplayed') list = list.filter((g) => !stats(g).plays);
  else if (state.statusFilter) list = list.filter((g) => (state.statusFilter === 'none' ? !gameState(g).status : gameState(g).status === state.statusFilter));
  if (q) list = list.filter((g) => g.name.toLowerCase().includes(q) || g.file.toLowerCase().includes(q));
  list = [...list];
  const sort = state.filter === 'recent' && state.sort === 'name' ? 'recent' : state.sort;
  if (sort === 'recent') list.sort((a, b) => stats(b).last - stats(a).last);
  else if (sort === 'plays') list.sort((a, b) => stats(b).plays - stats(a).plays || a.name.localeCompare(b.name));
  return list;
}

function renderNav() {
  const nav = $('#nav');
  nav.innerHTML = '';
  const counts = {};
  for (const g of state.games) counts[g.system] = (counts[g.system] || 0) + 1;
  const recentCount = state.games.filter((g) => stats(g).last).length;

  const item = (id, label, count, color) =>
    el('button', { class: `nav-item${['library', 'game'].includes(state.view) && state.filter === id ? ' active' : ''}`, onclick: () => setFilter(id) },
      color ? el('span', { class: 'swatch', style: `background:${color}` }) : null,
      label,
      el('span', { class: 'count' }, String(count)));

  nav.append(item('all', '🎮 Tous les jeux', state.games.length));
  nav.append(item('favorites', '⭐ Favoris', state.games.filter(isFav).length));
  nav.append(item('recent', '🕒 Récents', recentCount));
  nav.append(el('div', { class: 'nav-sep' }));
  for (const s of state.systems) if (counts[s.id]) nav.append(item(s.id, s.name, counts[s.id], s.color));

  nav.append(el('div', { class: 'nav-sep' }));
  nav.append(el('div', { class: 'nav-head' }, 'Collections',
    el('button', { title: 'Nouvelle collection', 'aria-label': 'Nouvelle collection', onclick: () => newCollection() }, '＋')));
  for (const [name, paths] of Object.entries(collections())) {
    const n = state.games.filter((g) => paths.includes(g.path)).length;
    nav.append(item(COL + name, `📚 ${name}`, n));
  }
}

function setFilter(id) {
  state.filter = id;
  state.selected = 0;
  showView('library');
  renderNav();
  renderGrid();
}

function cardFor(g, i) {
  const sys = state.sysById[g.system] || { name: g.system, color: '#444' };
  const cover = g.cover
    ? el('img', { src: g.cover, loading: 'lazy', alt: '' })
    : el('div', { class: 'placeholder', style: `background:linear-gradient(160deg, ${sys.color}, #12141c)` },
        el('span', { class: 'ph-sys' }, sys.name),
        el('span', { class: 'ph-name' }, g.name));
  return el('div', {
    class: `card${i === state.selected ? ' selected' : ''}${isFav(g) ? ' fav' : ''}`,
    title: g.file,
    'data-i': i,
    onclick: () => { select(i, false); openGame(g); },
    oncontextmenu: (e) => { e.preventDefault(); select(i, false); showCtx(g, e.clientX, e.clientY); },
  },
    el('div', { class: 'cover' }, cover, isFav(g) ? el('span', { class: 'fav-star', title: 'Favori' }, '⭐') : null,
      gameState(g).status ? el('span', { class: 'status-badge', title: STATUS[gameState(g).status][1] }, STATUS[gameState(g).status][0]) : null,
      gameState(g).rating ? el('span', { class: 'rating', title: `Ma note : ${gameState(g).rating}/5` }, `★ ${gameState(g).rating}`) : null, el('div', { class: 'play', onclick: (e) => { e.stopPropagation(); launchGame(g); } }, '▶')),
    el('div', { class: 'title' }, g.name),
    el('div', { class: 'meta' }, el('span', { class: 'swatch', style: `background:${sys.color}` }), sys.name));
}

function renderGrid() {
  state.visible = computeVisible();
  if (state.selected >= state.visible.length) state.selected = Math.max(0, state.visible.length - 1);
  const col = collectionOf(state.filter);
  const title = state.filter === 'all' ? 'Tous les jeux' : state.filter === 'recent' ? 'Récents' : state.filter === 'favorites' ? 'Favoris' : col !== null ? `📚 ${col}` : state.sysById[state.filter]?.name;
  $('#lib-title').textContent = title || 'Jeux';
  $('#col-rename').classList.toggle('hidden', col === null);
  $('#col-delete').classList.toggle('hidden', col === null);
  renderContinue();
  const grid = $('#grid');
  grid.replaceChildren(...state.visible.map(cardFor));
  $('#empty').classList.toggle('hidden', state.visible.length > 0 || state.search !== '' || state.statusFilter !== '' || collectionOf(state.filter) !== null);
}

/** Rangée « Continuer à jouer » : les derniers jeux lancés, en haut de « Tous les jeux ». */
function renderContinue() {
  const box = $('#continue');
  const recent = state.filter === 'all' && !state.search.trim() && !state.statusFilter
    ? state.games.filter((g) => stats(g).last).sort((a, b) => stats(b).last - stats(a).last).slice(0, 8)
    : [];
  box.classList.toggle('hidden', !recent.length);
  box.replaceChildren(...(recent.length ? [
    el('h2', {}, 'Continuer à jouer'),
    el('div', { class: 'continue-row' }, recent.map((g) => {
      const sys = state.sysById[g.system] || { name: g.system, color: '#444' };
      const st = stats(g);
      return el('div', { class: 'continue-item', role: 'button', tabindex: '0', title: g.file,
        onclick: () => openGame(g),
        onkeydown: (e) => { if (e.key === 'Enter') { e.preventDefault(); e.stopPropagation(); openGame(g); } },
        oncontextmenu: (e) => { e.preventDefault(); showCtx(g, e.clientX, e.clientY); } },
        el('div', { class: 'thumb' }, coverEl(g, sys)),
        el('div', { class: 'txt' }, el('strong', {}, g.name), el('span', {}, `${sys.name} · ${fmtDay(st.last)}`), st.time ? el('div', {}, el('span', {}, fmtDuration(st.time))) : null),
        el('button', { class: 'go', title: 'Jouer', 'aria-label': `Jouer à ${g.name}`, onclick: (e) => { e.stopPropagation(); launchGame(g); } }, '▶'));
    })),
  ] : []));
}

function select(i, scroll = true) {
  if (!state.visible.length) return;
  state.selected = Math.max(0, Math.min(i, state.visible.length - 1));
  document.querySelectorAll('.card.selected').forEach((c) => c.classList.remove('selected'));
  const card = document.querySelector(`.card[data-i="${state.selected}"]`);
  if (card) {
    card.classList.add('selected');
    if (scroll) card.scrollIntoView({ block: 'nearest', behavior: 'smooth' });
  }
}

function gridColumns() {
  return getComputedStyle($('#grid')).gridTemplateColumns.split(' ').length || 1;
}

// ---------- Page d'un jeu (clic gauche) ----------
const gameByPath = (p) => state.games.find((g) => g.path === p) || state.rawGames.find((g) => g.path === p);

function openGame(game) {
  if (state.view === 'library') state.gridScroll = $('#view-library').scrollTop;
  state.gamePath = game.path;
  showView('game');
  $('#view-game').scrollTop = 0;
  $('#view-game .gp-play')?.focus();
}

function closeGame() {
  showView('library');
  $('#view-library').scrollTop = state.gridScroll || 0;
  const i = state.visible.findIndex((g) => g.path === state.gamePath);
  if (i >= 0) select(i, false);
  $('#grid').focus({ preventScroll: true });
}

/** Durée façon Steam : « 42 minutes », « 3,5 heures ». */
function fmtDuration(ms) {
  const min = Math.round((ms || 0) / 60000);
  if (min < 1) return 'moins d’une minute';
  if (min < 60) return `${min} minute${min > 1 ? 's' : ''}`;
  const h = min / 60;
  return `${h.toLocaleString('fr', { maximumFractionDigits: h < 10 ? 1 : 0 })} heure${h >= 2 ? 's' : ''}`;
}

function fmtDay(ts) {
  if (!ts) return 'jamais';
  const day = (t) => new Date(t).setHours(0, 0, 0, 0);
  const diff = Math.round((day(Date.now()) - day(ts)) / 86400000);
  if (diff === 0) return 'aujourd’hui';
  if (diff === 1) return 'hier';
  if (diff < 7) return `il y a ${diff} jours`;
  return new Date(ts).toLocaleDateString('fr', { day: 'numeric', month: 'long', year: diff > 300 ? 'numeric' : undefined });
}

/** Émulateur qui lancera ce jeu, d'après les réglages. */
function emulatorFor(game) {
  const list = state.config.emulators.filter((e) => e.systems.includes(game.system));
  const def = list.find((e) => e.id === state.config.defaults[game.system]);
  if (def) return { emu: def, label: def.name, sub: list.length > 1 ? 'Émulateur par défaut pour cette console' : 'Seul émulateur pour cette console', list };
  if (list.length === 1) return { emu: list[0], label: list[0].name, sub: 'Seul émulateur pour cette console', list };
  if (list.length) return { emu: null, label: 'Choisi au lancement', sub: `${list.length} émulateurs possibles : ${list.map((e) => e.name).join(', ')}`, list };
  return { emu: null, label: 'Aucun', sub: 'Aucun émulateur configuré pour cette console', list };
}

function coverEl(g, sys, cls = 'placeholder') {
  return g.cover
    ? el('img', { src: g.cover, alt: '' })
    : el('div', { class: cls, style: `background:linear-gradient(160deg, ${sys.color}, #12141c)` },
        el('span', { class: 'ph-sys' }, sys.name), el('span', { class: 'ph-name' }, g.name));
}

const RA_NOTES = {
  nocreds: ['Connecte ton compte RetroAchievements pour voir les succès de ce jeu.', 'Ouvrir les réglages'],
  unsupported: ['RetroAchievements ne gère pas cette console.'],
  nogame: ["Ce jeu n'a pas de succès sur RetroAchievements (ou sa version n'est pas reconnue)."],
};

const RA_SORTS = {
  site: ['Ordre du jeu', null],
  most: ['Les plus obtenus', (a, b) => b.awarded - a.awarded],
  least: ['Les moins obtenus', (a, b) => a.awarded - b.awarded],
  low: ['Le moins de points', (a, b) => a.points - b.points],
  high: ['Le plus de points', (a, b) => b.points - a.points],
};
let raSort = 'site';

function fillAchievements(box, r) {
  if (r.status !== 'ok') {
    const [text, action] = RA_NOTES[r.status] || [`Succès indisponibles : ${r.error}`];
    return box.replaceChildren(...[
      el('span', { class: 'ra-note' }, text),
      action ? el('button', { class: 'btn small', onclick: () => showView('settings') }, action) : null,
    ].filter(Boolean));
  }
  const pct = r.total ? Math.round((r.earned / r.total) * 100) : 0;
  box.replaceChildren(...[
    el('div', { class: 'ra-head' },
      el('div', { class: 'txt' },
        el('strong', {}, `${r.earned} / ${r.total} succès · ${r.earnedPoints} / ${r.points} points`),
        el('div', { class: 'gp-progress' }, el('div', { style: `width:${pct}%` }))),
      el('a', { href: r.url, target: '_blank', rel: 'noreferrer', class: 'ra-link' }, 'Voir sur RetroAchievements')),
    r.by === 'title' ? el('div', { class: 'ra-note' }, "Jeu retrouvé d'après son nom : si ta ROM est une autre version, certains succès peuvent ne pas s'appliquer.") : null,
    el('label', { class: 'ra-sort' }, 'Trier par ',
      el('select', { onchange: (e) => { raSort = e.target.value; fillAchievements(box, r); } },
        ...Object.entries(RA_SORTS).map(([k, [label]]) => el('option', { value: k, selected: k === raSort }, label)))),
    el('div', { class: 'ra-list' }, [...r.achievements].sort(RA_SORTS[raSort][1] || (() => 0)).map((a) => el('div', { class: `ra-item${a.earned ? ' earned' : ''}`, title: a.earned ? `Débloqué le ${a.earned}` : 'Pas encore débloqué' },
      el('img', { src: a.badge, alt: '', loading: 'lazy' }),
      el('div', { class: 'txt' }, el('strong', {}, a.title), el('span', {}, a.description)),
      el('span', { class: 'pts' }, `${a.points} pts`, a.awarded ? el('small', {}, `${a.awarded.toLocaleString('fr-FR')} joueurs`) : null)))),
  ].filter(Boolean));
}

/** Statut, note et collections du jeu, modifiables depuis sa page. */
function mineBox(g) {
  const gs = gameState(g);
  const names = Object.keys(collections());
  const rate = (n) => saveMeta(api.setGameRating(g.path, gs.rating === n ? 0 : n));
  return el('div', { class: 'gp-box gp-mine' },
    el('div', { class: 'row' }, el('span', { class: 'lbl' }, 'Statut'),
      ...Object.entries(STATUS).map(([k, [ico, label]]) =>
        el('button', { class: `chip${gs.status === k ? ' on' : ''}`, onclick: () => saveMeta(api.setGameStatus(g.path, gs.status === k ? '' : k)) }, `${ico} ${label}`))),
    el('div', { class: 'row stars' }, el('span', { class: 'lbl' }, 'Ma note'),
      ...[1, 2, 3, 4, 5].map((n) => el('button', { class: n <= (gs.rating || 0) ? 'on' : '', title: `${n} / 5`, 'aria-label': `${n} sur 5`, onclick: () => rate(n) }, '★')),
      gs.rating ? el('button', { class: 'clear', onclick: () => saveMeta(api.setGameRating(g.path, 0)) }, 'effacer') : null),
    el('div', { class: 'row' }, el('span', { class: 'lbl' }, 'Collections'),
      ...names.map((n) => el('button', { class: `chip${inCollection(g, n) ? ' on' : ''}`, onclick: () => saveMeta(api.toggleInCollection(g.path, n, !inCollection(g, n))) }, n)),
      el('button', { class: 'chip', onclick: () => newCollection(g) }, '＋ Nouvelle')));
}

/** Notes libres : enregistrées pendant la frappe, sans rafraîchir la page. */
function notesBox(g) {
  const area = el('textarea', { class: 'gp-notes', rows: '5', maxlength: '20000', placeholder: 'Où tu en es, codes, astuces…', 'aria-label': 'Notes sur ce jeu' });
  area.value = gameState(g).notes || '';
  let timer = null;
  const save = async () => {
    clearTimeout(timer);
    const r = await api.setGameNotes(g.path, area.value);
    if (!r.ok) return toast(r.error, 'error');
    state.config = r.config;
  };
  area.addEventListener('input', () => { clearTimeout(timer); timer = setTimeout(save, 600); });
  area.addEventListener('blur', save);
  return el('div', { class: 'gp-box' }, area);
}

/** Version lancée sans demander (choix mémorisé), ou null. */
function chosenVersion(g) {
  const p = state.config.versionChoice?.[g.group];
  return versionsOf(g).find((v) => v.path === p) || null;
}

/** Choix de la version lancée, depuis la page du jeu. */
function versionsBox(g) {
  const cur = chosenVersion(g);
  const opt = (label, sub, on, fn) => el('button', { class: `vopt${on ? ' on' : ''}`, role: 'radio', 'aria-checked': String(on), onclick: fn },
    el('span', { class: 'radio' }), el('span', { class: 'txt' }, el('strong', {}, label), sub ? el('small', {}, sub) : null));
  return el('div', { class: 'gp-box version-list', role: 'radiogroup' },
    opt('Demander à chaque lancement', '', !cur, () => saveMeta(api.setVersionChoice(g.group, ''))),
    ...g.versions.map((v) => opt(v.versionLabel || v.file, v.file, cur?.path === v.path, () => saveMeta(api.setVersionChoice(g.group, v.path)))));
}

/** Fenêtre « Sélectionnez une version à lancer » : renvoie { game, remember } ou null. */
function chooseVersion(g) {
  return new Promise((resolve) => {
    const modal = $('#version-modal');
    const versions = g.versions;
    const recent = [...versions].sort((a, b) => (state.config.stats[b.path]?.last || 0) - (state.config.stats[a.path]?.last || 0))[0];
    let sel = versions.indexOf(recent);
    const list = $('#version-list');
    const paint = () => list.replaceChildren(...versions.map((v, i) => el('button', {
      class: `vopt${i === sel ? ' on' : ''}`, role: 'radio', 'aria-checked': String(i === sel), title: v.path,
      onclick: () => { sel = i; paint(); },
      ondblclick: () => ok(),
    }, el('span', { class: 'radio' }), el('span', { class: 'txt' }, el('strong', {}, v.versionLabel || v.file), el('small', {}, v.file)))));
    const close = (val) => {
      modal.classList.add('hidden');
      document.removeEventListener('keydown', onKey, true);
      state.versionPicker = null;
      resolve(val);
    };
    const ok = () => close({ game: versions[sel], remember: $('#version-remember').checked });
    const cancel = () => close(null);
    const move = (d) => { sel = (sel + d + versions.length) % versions.length; paint(); };
    const onKey = (e) => {
      if (e.key === 'Tab') return;
      e.stopImmediatePropagation();
      if (e.key === 'Escape') { e.preventDefault(); cancel(); }
      else if (e.key === 'Enter') { e.preventDefault(); ok(); }
      else if (e.key === 'ArrowDown' || e.key === 'ArrowUp') { e.preventDefault(); move(e.key === 'ArrowDown' ? 1 : -1); list.querySelector('.vopt.on')?.focus(); }
    };
    $('#version-title').textContent = g.name;
    $('#version-sub').textContent = `Sélectionnez une version à lancer (${versions.length})`;
    $('#version-remember').checked = false;
    $('#version-ok').onclick = ok;
    $('#version-cancel').onclick = cancel;
    paint();
    state.versionPicker = { move, ok, cancel };
    document.addEventListener('keydown', onKey, true);
    modal.classList.remove('hidden');
    list.querySelector('.vopt.on')?.focus();
  });
}

/** Applique la réponse d'un appel de statut / note / collection (config à jour, ou message d'erreur). */
async function saveMeta(promise) {
  const r = await promise;
  if (!r.ok) toast(r.error, 'error');
  applyConfig(r.config);
  return r;
}

async function newCollection(game) {
  const name = await askName('', 'Nouvelle collection');
  if (name === null) return;
  const r = await saveMeta(api.createCollection(name, game?.path));
  if (r.ok && !game) toast(`Collection « ${r.value} » créée : ajoute-y des jeux par clic droit`, 'ok');
  return r;
}

async function renameCollection() {
  const old = collectionOf(state.filter);
  const name = await askName(old, 'Renommer la collection');
  if (name === null) return;
  const r = await saveMeta(api.renameCollection(old, name));
  if (r.ok) setFilter(COL + r.value);
}

async function deleteCollection() {
  const name = collectionOf(state.filter);
  if (!confirm(`Supprimer la collection « ${name} » ? Les jeux ne sont pas supprimés.`)) return;
  await saveMeta(api.deleteCollection(name));
  setFilter('all');
}

/** Ouvre la page d'un jeu tiré au hasard dans la liste affichée. */
function randomGame() {
  const list = state.visible;
  if (!list.length) return toast('Aucun jeu dans cette liste.');
  let g = list[Math.floor(Math.random() * list.length)];
  if (list.length > 1 && g.path === state.randomLast) g = list[(list.indexOf(g) + 1) % list.length]; // pas deux fois de suite le même
  state.randomLast = g.path;
  select(state.visible.indexOf(g), false);
  openGame(g);
}

function renderGamePage() {
  const page = $('#view-game');
  const g = gameByPath(state.gamePath);
  if (!g) return closeGame();
  const sys = state.sysById[g.system] || { name: g.system, color: '#444' };
  const st = stats(g);
  const emu = emulatorFor(g);
  const ext = (g.file.match(/\.[^.]+$/) || [''])[0].toUpperCase().slice(1);
  const folder = g.path.slice(0, g.path.length - g.file.length).replace(/[\\/]$/, '');
  const ctx = (e) => { e.preventDefault(); e.stopPropagation(); showCtx(g, e.clientX, e.clientY); };

  // Temps de jeu de toute la console, pour la barre « part de ton temps »
  const sysTime = state.games.filter((x) => x.system === g.system).reduce((t, x) => t + (stats(x).time || 0), 0);
  const others = state.games
    .filter((x) => x.system === g.system && x.path !== g.path)
    .sort((a, b) => stats(b).last - stats(a).last || a.name.localeCompare(b.name, 'fr'));

  const stat = (ico, k, v, title) => el('div', { class: 'gp-stat', title: title || '' },
    el('span', { class: 'ico' }, ico), el('div', {}, el('div', { class: 'k' }, k), el('div', { class: 'v' }, v)));
  const icon = (ico, title, fn) => el('button', { class: 'gp-icon', title, 'aria-label': title, onclick: fn }, ico);

  const size = el('dd', {}, '…');
  const ra = el('div', { class: 'gp-box gp-ra' }, el('span', { class: 'ra-note' }, 'Chargement…'));
  const activity = st.plays
    ? [
        el('div', { class: 'gp-activity' },
          el('div', { class: 'big' }, String(st.plays)),
          el('div', { class: 'txt' }, el('strong', {}, `Lancé ${st.plays} fois`), `Dernière session : ${fmtDay(st.last)}`)),
        st.time ? el('div', { class: 'gp-activity' },
          el('div', { class: 'txt', style: 'flex:1' },
            el('strong', {}, `${fmtDuration(st.time)} de jeu`),
            `${Math.round((st.time / (sysTime || st.time)) * 100)} % de ton temps de jeu sur ${sys.name}`,
            el('div', { class: 'gp-progress' }, el('div', { style: `width:${(st.time / (sysTime || st.time)) * 100}%` })))) : null,
      ]
    : [el('div', { class: 'gp-activity' }, el('div', { class: 'big' }, '0'),
        el('div', { class: 'txt' }, el('strong', {}, 'Pas encore joué'), 'Clique sur « Jouer » pour lancer ta première partie.'))];

  page.replaceChildren(
    el('div', { class: 'gp-hero', oncontextmenu: ctx },
      el('div', { class: 'gp-hero-bg', style: g.cover ? `background-image:url("${g.cover}")` : `background:linear-gradient(135deg, ${sys.color}, #12141c 75%)` }),
      el('button', { class: 'gp-back', onclick: closeGame, title: 'Retour (Échap)' }, '← Bibliothèque'),
      el('span', { class: 'gp-tag' }, el('span', { class: 'swatch', style: `background:${sys.color}` }), sys.name),
      el('div', { class: 'gp-hero-inner' },
        el('div', { class: 'gp-poster' }, coverEl(g, sys)),
        el('div', { class: 'gp-heading' },
          el('h1', { class: 'gp-title' }, g.name),
          identBadge(g)))),

    el('div', { class: 'gp-bar' },
      el('button', { class: 'gp-play', onclick: () => launchGame(g) }, el('span', { class: 'tri' }, '▶'), 'JOUER'),
      stat('🕒', 'Dernière session', fmtDay(st.last)),
      stat('⏱', 'Temps de jeu', st.time ? fmtDuration(st.time) : st.plays ? 'non mesuré' : '—',
        st.plays && !st.time ? 'Le temps de jeu est mesuré à partir des prochaines parties' : ''),
      stat('🎮', 'Émulateur', emu.label, emu.sub),
      el('div', { class: 'gp-tools' },
        icon('⚙', "Modifier les paramètres dans l'émulateur", () => openGameEmulator(g)),
        icon('📂', "Afficher dans l'explorateur", () => api.revealGame(g.path)),
        icon('⋯', 'Plus d’options', (e) => { e.stopPropagation(); const r = e.currentTarget.getBoundingClientRect(); showCtx(g, r.right - 280, r.bottom + 6); }))),

    el('div', { class: 'gp-body' },
      el('div', {},
        el('section', { class: 'gp-section' }, el('h2', { class: 'gp-h' }, 'Ma fiche'), mineBox(g)),
        g.versions ? el('section', { class: 'gp-section' }, el('h2', { class: 'gp-h' }, `Versions (${g.versions.length})`), versionsBox(g)) : null,
        el('section', { class: 'gp-section' }, el('h2', { class: 'gp-h' }, 'Notes'), notesBox(g)),
        el('section', { class: 'gp-section' }, el('h2', { class: 'gp-h' }, 'Activité'), el('div', { class: 'gp-box' }, ...activity)),
        el('section', { class: 'gp-section' }, el('h2', { class: 'gp-h' }, '🏆 Succès'), ra),
        el('section', { class: 'gp-section' }, el('h2', { class: 'gp-h' }, 'Informations'),
          el('dl', { class: 'gp-box gp-info' },
            el('dt', {}, 'Console'), el('dd', {}, sys.name),
            el('dt', {}, 'Fichier'), el('dd', {}, g.file),
            el('dt', {}, 'Format'), el('dd', {}, ext || '—'),
            el('dt', {}, 'Taille sur le disque'), size,
            el('dt', {}, 'Dossier'), el('dd', {}, folder),
            g.name !== g.origName ? [el('dt', {}, "Nom d'origine"), el('dd', {}, g.origName)] : null))),
      el('aside', {},
        el('section', { class: 'gp-section' }, el('h2', { class: 'gp-h' }, 'Émulateur'),
          el('div', { class: 'gp-box gp-emu' },
            el('span', { class: 'name' }, emu.label),
            el('button', { class: 'btn small', onclick: () => {
              state.tab = (emu.emu || emu.list[0])?.id || 'general';
              showView('settings');
            } }, emu.list.length ? 'Réglages' : 'Ajouter'),
            el('span', { class: 'sub' }, emu.sub))),
        el('section', { class: 'gp-section' }, el('h2', { class: 'gp-h' }, 'Contenu pour ce jeu'), contentBox(g)),
        others.length ? el('section', { class: 'gp-section' },
          el('h2', { class: 'gp-h' }, `Autres jeux ${sys.name}`),
          el('div', { class: 'gp-box' },
            el('div', { class: 'gp-others' }, others.slice(0, 12).map((o) => el('button', { class: 'gp-other', title: o.name, onclick: () => openGame(o) },
              o.cover ? el('img', { src: o.cover, alt: o.name, loading: 'lazy' })
                : el('span', { class: 'ph', style: `background:linear-gradient(160deg, ${sys.color}, #12141c)` }, o.name)))),
            el('div', { class: 'gp-more' },
              `${others.length + 1} jeux sur cette console · `,
              el('button', { onclick: () => setFilter(g.system) }, 'Tout voir')))) : null)));

  api.raGame({ path: g.path, file: g.file, name: g.origName, system: g.system }).then((r) => {
    if (state.gamePath === g.path) fillAchievements(ra, r);
  });

  api.gameInfo(g.path).then((info) => {
    if (state.gamePath !== g.path) return;
    size.textContent = !info.exists ? 'Fichier introuvable' : info.size == null ? '—' : info.size >= 1073741824 ? fmtGo(info.size) : fmtSize(info.size);
    size.classList.toggle('missing', !info.exists);
  });
}

// ---------- Contenu pour ce jeu : manuel numérisé et codes de triche ----------
// Réponses gardées pendant la session : la page se redessine souvent (lancement, statut…) sans tout re-chercher.
const contentCache = new Map(); // "manual|chemin" / "cheats|chemin" -> promesse
const contentGame = (g) => ({ path: g.path, file: g.file, name: g.name, system: g.system });
function contentOf(kind, g) {
  const k = `${kind}|${g.path}`;
  if (!contentCache.has(k)) {
    const p = (kind === 'manual' ? api.gameManual : api.gameCheats)(contentGame(g));
    contentCache.set(k, p);
    p.then((r) => { if (r.status === 'error') contentCache.delete(k); }); // réessayé à la prochaine ouverture
  }
  return contentCache.get(k);
}

function contentBox(g) {
  const manual = el('div', { class: 'gp-doc-row' }, el('span', { class: 'ra-note' }, 'Recherche du manuel…'));
  const cheats = el('div', { class: 'gp-doc-row' }, el('span', { class: 'ra-note' }, 'Recherche des codes de triche…'));
  contentOf('manual', g).then((r) => { if (state.gamePath === g.path) fillManual(manual, g, r); });
  contentOf('cheats', g).then((r) => { if (state.gamePath === g.path) fillCheats(cheats, g, r); });
  return el('div', { class: 'gp-box gp-content' }, manual, cheats);
}

const docTile = (thumb, title, sub, onclick, tip) => el('button', { class: 'gp-doc', onclick, title: tip || '' },
  thumb, el('span', { class: 'txt' }, el('strong', {}, title), el('span', {}, sub)));

function fillManual(box, g, r) {
  const choose = el('button', { class: 'link-btn', onclick: async () => {
    if ((await api.pickManual(g.path)).ok) { contentCache.delete(`manual|${g.path}`); renderGamePage(); }
  } }, r.status === 'ok' ? 'Utiliser un autre PDF…' : 'Choisir un PDF…');
  const actions = el('div', { class: 'gp-doc-actions' }, choose,
    r.custom ? el('button', { class: 'link-btn', onclick: async () => {
      await api.clearManual(g.path); contentCache.delete(`manual|${g.path}`); renderGamePage();
    } }, 'Revenir au manuel trouvé') : null);
  if (r.status !== 'ok') {
    return box.replaceChildren(
      el('div', { class: 'gp-doc off' }, el('span', { class: 'doc-ico' }, '📖'),
        el('span', { class: 'txt' }, el('strong', {}, 'Manuel du jeu'),
          el('span', {}, r.status === 'none' ? 'Aucun manuel numérisé trouvé pour ce jeu' : `Recherche impossible : ${r.error}`))),
      actions);
  }
  const thumb = r.thumb ? el('img', { class: 'doc-thumb', src: r.thumb, alt: '' }) : el('span', { class: 'doc-ico' }, '📖');
  const tile = docTile(thumb, 'Manuel du jeu', r.source === 'local' ? `${r.title} · sur ton ordinateur` : `${r.title} · archive.org`, async () => {
    tile.classList.add('busy');
    tile.querySelector('.txt span').textContent = r.source === 'local' ? 'Ouverture…' : 'Téléchargement du manuel…';
    const res = await api.openManual(contentGame(g), r.id, r.title);
    tile.classList.remove('busy');
    tile.querySelector('.txt span').textContent = r.source === 'local' ? `${r.title} · sur ton ordinateur` : `${r.title} · archive.org`;
    if (!res.ok) toast(`Impossible d'ouvrir le manuel : ${res.error}`, 'error');
  }, 'Ouvrir le manuel');
  box.replaceChildren(tile, actions);
}

function fillCheats(box, g, r) {
  const sys = state.sysById[g.system]?.name || g.system;
  if (r.status !== 'ok') {
    const why = r.status === 'unsupported' ? `Pas de base de codes de triche pour ${sys}`
      : r.status === 'none' ? 'Aucun code de triche trouvé pour ce jeu' : `Recherche impossible : ${r.error}`;
    return box.replaceChildren(el('div', { class: 'gp-doc off' }, el('span', { class: 'doc-ico' }, '🎯'),
      el('span', { class: 'txt' }, el('strong', {}, 'Codes de triche'), el('span', {}, why))));
  }
  box.replaceChildren(docTile(el('span', { class: 'doc-ico' }, '🎯'), 'Codes de triche',
    `${r.count.toLocaleString('fr-FR')} code${r.count > 1 ? 's' : ''} avec leurs effets`, () => openCheats(g, r), r.name));
}

/** « 9201A570+0000D1F8+… » -> une paire par ligne (Action Replay DS / GBA), sinon un code par ligne. */
function fmtCheat(code) {
  const parts = code.split('+').map((s) => s.trim()).filter(Boolean);
  if (parts.length >= 2 && parts.length % 2 === 0 && parts.every((p) => /^[0-9a-f]{8}$/i.test(p))) {
    const lines = [];
    for (let i = 0; i < parts.length; i += 2) lines.push(`${parts[i]} ${parts[i + 1]}`);
    return lines.join('\n');
  }
  return parts.join('\n');
}

async function copyText(text) {
  try { await navigator.clipboard.writeText(text); } catch {
    const t = el('textarea', { style: 'position:fixed;opacity:0' }); t.value = text; document.body.append(t); t.select();
    document.execCommand('copy'); t.remove();
  }
}

const CHEAT_HELP = {
  nds: 'melonDS : System → Setup cheat codes, puis colle le code dans un nouveau code.',
  ps1: 'DuckStation : propriétés du jeu → Triches.',
  psp: 'PPSSPP : menu pause → Triches (codes CWCheat).',
};
const cheatsOpen = () => !$('#cheats-modal').classList.contains('hidden');
function closeCheats() { $('#cheats-modal').classList.add('hidden'); }

const normCode = (code) => String(code).toUpperCase().replace(/[^0-9A-Z]/g, ''); // comme lib/cheatinstall.js

async function openCheats(g, r) {
  const norm = (s) => s.normalize('NFD').replace(/[̀-ͯ]/g, '').toLowerCase();
  const emulatorId = emulatorFor(g).emu?.id || null;
  // Émulateur qui recevra les codes, et codes déjà actifs dedans
  const st = await api.cheatState(contentGame(g), emulatorId);
  let active = new Set(st.active);
  const list = el('div', { class: 'cheat-list' });
  const count = el('span', { class: 'cheat-count' });
  const activeLabel = el('span');
  const onlyActive = el('input', { type: 'checkbox', onchange: () => draw(search.value) });

  const markRow = (row) => {
    const on = active.has(row.dataset.key);
    row.classList.toggle('on', on);
    const b = row.querySelector('.use');
    if (!b) return;
    b.textContent = on ? '✓ Activé' : `Utiliser dans ${st.emulator}`;
    b.className = `btn small use${on ? ' on' : ' primary'}`;
    b.title = on ? `Retirer ce code de ${st.emulator}` : `Ajoute le code dans ${st.emulator} et active les triches`;
  };
  const refreshActive = () => {
    activeLabel.textContent = active.size ? `Actifs seulement (${active.size})` : 'Actifs seulement';
    for (const row of list.querySelectorAll('.cheat')) markRow(row);
  };
  const toggle = async (c, row, btn) => {
    const on = !active.has(row.dataset.key);
    btn.disabled = true;
    const res = await api.useCheat(contentGame(g), emulatorId, { desc: c.desc, code: c.code, extra: c.extra }, on);
    btn.disabled = false;
    if (!res.ok) return toast(res.error, 'error');
    const replaced = on && res.single && active.size > 0;
    active = new Set(res.active);
    refreshActive();
    if (replaced) toast(`${res.emulator} n'accepte qu'un code à la fois : l'ancien a été retiré.`, 'info');
    else if (on) toast(`« ${c.desc} » ajouté à ${res.emulator} : actif au prochain lancement du jeu.`, 'ok');
    if (onlyActive.checked) draw(search.value);
  };

  const draw = (q) => {
    const words = norm(q).split(/\s+/).filter(Boolean);
    let shown = 0;
    const out = [];
    for (const grp of r.groups) {
      const head = norm(grp.title);
      const rows = grp.cheats.filter((c) => (!words.length || words.every((w) => head.includes(w) || norm(c.desc).includes(w)))
        && (!onlyActive.checked || active.has(normCode(c.code))));
      if (!rows.length) continue;
      if (grp.title) out.push(el('div', { class: 'cheat-group' }, grp.title));
      for (const c of rows) {
        const text = fmtCheat(c.code);
        const row = el('div', { class: 'cheat', 'data-key': normCode(c.code) });
        row.append(
          el('div', { class: 'desc' }, c.desc),
          el('div', { class: 'acts' },
            st.supported ? el('button', { class: 'btn small use', onclick: (e) => toggle(c, row, e.currentTarget) }) : null,
            el('button', { class: 'btn small', onclick: async (e) => {
              const b = e.currentTarget;
              await copyText(text);
              b.textContent = 'Copié ✓';
              setTimeout(() => { b.textContent = 'Copier'; }, 1400);
            } }, 'Copier')),
          el('pre', { class: 'code' }, text));
        markRow(row);
        out.push(row);
        shown++;
      }
    }
    count.textContent = words.length || onlyActive.checked ? `${shown} / ${r.count} codes` : `${r.count} codes`;
    list.replaceChildren(...(out.length ? out : [el('p', { class: 'ra-note' },
      onlyActive.checked && !active.size ? 'Aucun code actif pour ce jeu.' : 'Aucun code ne correspond à ta recherche.')]));
    list.scrollTop = 0;
  };

  const search = el('input', { type: 'search', placeholder: 'Rechercher un effet (money, speed, items…)', autocomplete: 'off', oninput: (e) => draw(e.target.value) });
  const help = st.supported
    ? `« Utiliser » ajoute le code dans ${st.emulator} et y active les triches : il s'applique au prochain lancement du jeu (relance-le s'il tourne déjà). « ✓ Activé » le retire.`
    : `${st.emulator ? `${st.emulator} ne peut pas encore recevoir les codes tout seul` : "Aucun émulateur n'est configuré pour cette console"} : copie un code et ajoute-le dans ses triches. ${CHEAT_HELP[g.system] || 'RetroArch : Menu rapide → Triches.'}`;
  $('#cheats-modal').replaceChildren(el('div', { class: 'cheats-win', role: 'dialog', 'aria-label': 'Codes de triche' },
    el('header', { class: 'win-head' },
      el('div', {}, el('h1', {}, `Codes de triche · ${g.name}`), el('div', { class: 'cheat-src' }, `${r.name} · base libretro (RetroArch)`)),
      el('button', { class: 'btn', onclick: closeCheats }, '✕ Fermer')),
    el('div', { class: 'cheat-tools' }, search,
      st.supported ? el('label', { class: 'cheat-only' }, onlyActive, activeLabel) : null, count),
    el('p', { class: 'hint' }, help, ' Évite d’activer beaucoup de codes à la fois : certains se contredisent ou demandent un code « maître ».'),
    list));
  $('#cheats-modal').classList.remove('hidden');
  draw('');
  refreshActive();
  search.focus();
}
$('#cheats-modal').addEventListener('mousedown', (e) => { if (e.target.id === 'cheats-modal') closeCheats(); });

api.onGameExited(({ path: p, stats: s }) => {
  if (s) state.config.stats[p] = s;
  if (state.view === 'game' && state.gamePath === p) renderGamePage();
  else if (state.view === 'library') renderContinue();
});

// ---------- Mods d'un jeu ----------
// Patchs IPS / BPS / UPS : le launcher les applique à une copie de la ROM au lancement (lib/mods.js).
const modsOpen = () => !$('#mods-modal').classList.contains('hidden');
function closeMods() { $('#mods-modal').classList.add('hidden'); }
$('#mods-modal').addEventListener('mousedown', (e) => { if (e.target.id === 'mods-modal') closeMods(); });

function openMods(g) {
  const box = el('div', { class: 'mods-list' });
  const drop = el('div', { class: 'mods-drop' }, 'Glisse ici un patch (.ips, .bps, .ups), une archive (.zip, .7z, .rar) ou un dossier de mod');
  let mods = [];

  const draw = () => {
    box.replaceChildren(...(mods.length ? mods.map((m) => el('div', { class: `mod${m.enabled ? ' on' : ''}${m.missing ? ' missing' : ''}` },
      el('label', { class: 'mod-name' },
        el('input', { type: 'checkbox', checked: m.enabled, onchange: async (e) => { update(await api.toggleMod(g, m.id, e.target.checked)); } }),
        el('span', {}, m.name), el('span', { class: 'mod-kind', title: m.emulator ? `Installé dans ${m.emulator}` : '' }, m.kind === 'folder' ? 'DOSSIER' : m.kind.toUpperCase()),
        m.missing ? el('span', { class: 'mod-kind bad' }, 'fichier perdu') : null),
      el('button', { class: 'btn small', title: 'Retirer ce mod', onclick: async () => { update(await api.removeMod(g, m.id)); } }, 'Retirer')))
      : [el('p', { class: 'ra-note' }, 'Aucun mod pour ce jeu.')]));
  };
  const update = (res) => {
    if (res.error) toast(res.error, 'error', 8000);
    mods = res.mods || mods;
    draw();
  };
  const add = async (files, pick) => {
    const res = await api.addMods(g, files, pick);
    if (res.added) toast(`${res.added} mod${res.added > 1 ? 's' : ''} ajouté${res.added > 1 ? 's' : ''} : actif${res.added > 1 ? 's' : ''} au prochain lancement.`, 'ok');
    update(res);
  };

  drop.addEventListener('dragover', (e) => { e.preventDefault(); drop.classList.add('over'); });
  drop.addEventListener('dragleave', () => drop.classList.remove('over'));
  drop.addEventListener('drop', (e) => {
    e.preventDefault();
    drop.classList.remove('over');
    const files = [...e.dataTransfer.files].map((f) => api.pathForFile(f)).filter(Boolean);
    if (files.length) add(files);
  });

  $('#mods-modal').replaceChildren(el('div', { class: 'cheats-win mods-win', role: 'dialog', 'aria-label': 'Mods' },
    el('header', { class: 'win-head' },
      el('div', {}, el('h1', {}, `Mods · ${g.name}`), el('div', { class: 'cheat-src' }, 'Patchs IPS / BPS / UPS · dossiers romfs / exefs / cheats (Switch, 3DS)')),
      el('button', { class: 'btn', onclick: closeMods }, '✕ Fermer')),
    el('div', { class: 'mods-body' },
      el('div', { class: 'mods-actions' },
        el('button', { class: 'btn primary', onclick: () => add() }, '＋ Ajouter un mod…'),
        el('button', { class: 'btn', onclick: () => add(null, 'folder') }, '📁 Ajouter un dossier…')),
      drop,
      el('p', { class: 'hint' }, "Patchs (jeux sur cartouche, DS, GBA…) : appliqués à une copie de la ROM à chaque lancement, ta ROM d'origine n'est jamais modifiée. Le jeu modifié a ses propres sauvegardes, et le patch doit correspondre à la bonne version de la ROM. Dossiers de mod (Switch : Ryujinx, Yuzu et forks ; 3DS : Azahar / Citra) : cocher copie le mod dans le dossier de l'émulateur, décocher le retire. Relance l'émulateur s'il tourne déjà."),
      box)));
  $('#mods-modal').classList.remove('hidden');
  draw();
  api.listMods(g.path).then(update);
}

// ---------- Menu clic droit d'un jeu ----------
const hideCtx = () => $('#ctx').classList.add('hidden');

function showCtx(game, x, y) {
  const ov = state.config.overrides?.[game.path] || {};
  const item = (label, fn) => el('button', { role: 'menuitem', onclick: () => { hideCtx(); fn(); } }, label);
  const menu = $('#ctx');
  // replaceChildren écrirait « null » pour les entrées absentes : on les retire d'abord
  menu.replaceChildren(...[
    item(isFav(game) ? '☆ Retirer des favoris' : '⭐ Ajouter aux favoris', () => toggleFavorite(game)),
    item('✏ Modifier le nom', () => renameGame(game)),
    item("🖼 Modifier l'image", () => pickCover(game)),
    game.ident ? item("🔎 Ce n'est pas le bon jeu ?", () => fixIdentity(game)) : null,
    item("⚙ Modifier les paramètres dans l'émulateur", () => openGameEmulator(game)),
    ...Object.keys(collections()).slice(0, 8).map((n) => inCollection(game, n)
      ? item(`➖ Retirer de « ${n} »`, () => saveMeta(api.toggleInCollection(game.path, n, false)))
      : item(`📚 Ajouter à « ${n} »`, () => saveMeta(api.toggleInCollection(game.path, n, true)))),
    item('📚 Nouvelle collection avec ce jeu…', () => newCollection(game)),
    item('🧩 Mods…', () => openMods(game)),
    item('💾 Ouvrir le dossier de sauvegarde', () => openSaveFolder(game)),
    game.system === 'wiiu' ? item('🎨 Ouvrir les packs graphiques', () => openGameEmulator(game, undefined, true)) : null,
    ov.name || ov.cover ? el('hr') : null,
    ov.name ? item("↺ Rétablir le nom d'origine", async () => applyConfig(await api.setGameName(game.path, ''))) : null,
    ov.cover ? item("↺ Rétablir l'image d'origine", async () => applyConfig(await api.clearGameCover(game.path))) : null,
  ].filter(Boolean));
  menu.classList.remove('hidden');
  const r = menu.getBoundingClientRect();
  menu.style.left = `${Math.max(8, Math.min(x, window.innerWidth - r.width - 8))}px`;
  menu.style.top = `${Math.max(8, Math.min(y, window.innerHeight - r.height - 8))}px`;
  menu.querySelector('button')?.focus();
}
document.addEventListener('click', hideCtx);
window.addEventListener('blur', hideCtx);
$('#grid').addEventListener('scroll', hideCtx);
$('#view-game').addEventListener('scroll', hideCtx, { passive: true });
// Bouton « précédent » de la souris : retour à la bibliothèque
window.addEventListener('mouseup', (e) => { if (e.button === 3 && state.view === 'game' && !inSettings() && !cheatsOpen() && !modsOpen()) { e.preventDefault(); closeGame(); } });

function askName(current, title = 'Modifier le nom') {
  return new Promise((resolve) => {
    $('#rename-title').textContent = title;
    const modal = $('#rename-modal');
    const input = $('#rename-input');
    const done = (v) => { modal.classList.add('hidden'); resolve(v); };
    input.value = current;
    modal.classList.remove('hidden');
    input.focus();
    input.select();
    $('#rename-ok').onclick = () => done(input.value);
    $('#rename-cancel').onclick = () => done(null);
    input.onkeydown = (e) => { if (e.key === 'Enter') { e.preventDefault(); done(input.value); } };
  });
}

async function toggleFavorite(game) {
  const on = !isFav(game);
  let config;
  for (const v of on ? [game] : versionsOf(game)) config = await api.setFavorite(v.path, on); // retire aussi ceux d'une autre version
  applyConfig(config);
}

async function renameGame(game) {
  const name = await askName(game.name);
  if (name === null) return;
  applyConfig(await api.setGameName(game.path, name));
}

async function pickCover(game) {
  const r = await api.pickGameCover(game.path);
  if (r.canceled) return;
  if (!r.ok) return toast(r.error, 'error');
  applyConfig(r.config);
  toast(`Image de « ${game.name} » modifiée`, 'ok');
}

/**
 * Ajoute le jeu à la liste de son émulateur puis ouvre celui-ci.
 * graphicPacks (Cemu) : indique comment ouvrir les packs graphiques du jeu au lieu de son profil.
 */
async function openGameEmulator(game, emulatorId, graphicPacks = false) {
  const name = `« ${game.name} »`;
  if (emulatorId === undefined) toast(`Ouverture ${graphicPacks ? 'des packs graphiques' : 'des réglages'} de ${name} dans l'émulateur…`, 'info', 4000);
  const r = await api.openGameEmulator(game, emulatorId, graphicPacks);
  if (r.choose) {
    const choice = await chooseEmulator(r.systemName, r.choose);
    return choice ? openGameEmulator(game, choice.id, graphicPacks) : undefined;
  }
  if (!r.ok) return toast(r.error, 'error', 8000);
  const { status, hint, error } = r.list || {};
  const where = graphicPacks ? 'clic droit sur le jeu → Edit graphic packs' : hint;
  const noPacks = graphicPacks && !r.graphicPacks?.installed
    ? ' Aucun pack installé pour l\'instant : bouton « Download latest community graphic packs » dans cette fenêtre.' : '';
  // La fenêtre du jeu s'est ouverte dans l'émulateur
  if (r.auto?.ok) {
    return toast(`${graphicPacks ? 'Packs graphiques' : 'Réglages'} de ${name} ouverts dans ${r.emulator}.${noPacks}`, 'ok', noPacks ? 10000 : 6000);
  }
  if (r.auto) {
    return toast(`${r.emulator} ouvert, mais la fenêtre de ${name} n'a pas pu s'ouvrir toute seule (${r.auto.error || r.auto.step}). ${capital(where)}.`, 'error', 12000);
  }
  if (status === 'added' || status === 'present') {
    return toast(`${r.emulator} ouvert : ${name} ${status === 'added' ? 'a été ajouté à' : 'est dans'} sa liste. ${capital(where)}.${noPacks}`, 'ok', 10000);
  }
  if (status === 'noconfig') {
    return toast(`${r.emulator} n'a encore jamais été configuré : termine sa configuration, ferme-le, puis refais cette action pour y ajouter ${name}.`, 'info', 10000);
  }
  if (status === 'error') return toast(`${r.emulator} ouvert, mais ${name} n'a pas pu être ajouté à sa liste : ${error}`, 'error', 10000);
  toast(`${r.emulator} ouvert (il n'a pas de liste de jeux : ses réglages s'appliquent à tous les jeux).`, 'ok', 8000);
}
const capital = (s) => (s ? s[0].toUpperCase() + s.slice(1) : '');

/** Ouvre le dossier où l'émulateur du jeu range sa sauvegarde (ou l'endroit le plus proche) */
async function openSaveFolder(game, emulatorId) {
  const name = `« ${game.name} »`;
  const r = await api.openSaveFolder(game, emulatorId);
  if (r.choose) {
    const choice = await chooseEmulator(r.systemName, r.choose);
    return choice ? openSaveFolder(game, choice.id) : undefined;
  }
  if (!r.ok) return toast(r.error, 'error', 8000);
  if (r.exact) return toast(`Sauvegarde de ${name} (${r.emulator}) ouverte.`, 'ok');
  const why = {
    nosave: `${name} n'a pas encore de sauvegarde dans ${r.emulator} : voici le dossier où elle sera créée.`,
    shared: `${r.emulator} range les sauvegardes de tous les jeux sur une même carte mémoire : la voici.`,
    unknown: `Jeu non identifié par ${r.emulator} : voici le dossier de toutes ses sauvegardes.`,
  }[r.reason];
  toast(why || `Dossier de sauvegarde de ${r.emulator} ouvert.`, 'info', 8000);
}

// ---------- Lancement ----------
async function launchGame(game, emulatorId, remember, version) {
  if (state.launching || state.versionPicker) return;
  // Plusieurs versions du jeu : celle mémorisée, sinon on demande laquelle lancer
  if (!version && game.versions) {
    version = chosenVersion(game);
    if (!version) {
      const pick = await chooseVersion(game);
      if (!pick) return;
      version = pick.game;
      if (pick.remember) await saveMeta(api.setVersionChoice(game.group, version.path));
    }
  }
  state.launching = true;
  const playBtn = $('#view-game .gp-play');
  if (playBtn) playBtn.disabled = true;
  try {
    const res = await api.launch(version || game, emulatorId, remember);
    if (res.choose) {
      const choice = await chooseEmulator(res.systemName, res.choose);
      state.launching = false;
      if (choice) return launchGame(game, choice.id, choice.remember, version);
      return;
    }
    if (!res.ok) return toast(res.error, 'error');
    state.config = res.config;
    toast(`▶ ${game.name} — lancé avec ${res.emulator}`, 'ok');
    const card = document.querySelector(`.card[data-i="${state.visible.indexOf(game)}"]`);
    card?.classList.add('launching');
    renderNav();
    if (state.view === 'game') renderGamePage();
  } finally {
    state.launching = false;
    if (playBtn?.isConnected) playBtn.disabled = false;
  }
}

function chooseEmulator(systemName, choices) {
  return new Promise((resolve) => {
    $('#modal-title').textContent = `Quel émulateur pour ${systemName} ?`;
    const box = $('#modal-choices');
    const close = (val) => {
      $('#modal').classList.add('hidden');
      resolve(val);
    };
    box.replaceChildren(...choices.map((c, i) =>
      el('button', { class: `btn${i === 0 ? ' primary' : ''}`, onclick: () => close({ id: c.id, remember: $('#modal-remember').checked }) }, c.name)));
    $('#modal-cancel').onclick = () => close(null);
    $('#modal').classList.remove('hidden');
    box.querySelector('button')?.focus();
  });
}

// ---------- Réglages ----------
function systemSelect(value, onchange) {
  return el('select', { onchange: (e) => onchange(e.target.value) },
    el('option', { value: 'auto', selected: value === 'auto' }, 'Console : automatique'),
    state.systems.map((s) => el('option', { value: s.id, selected: value === s.id }, s.name)));
}

async function renderFolders() {
  const box = $('#folders');
  const folders = state.config.romFolders;
  if (!folders.length) return box.replaceChildren(el('div', { class: 'none' }, 'Aucun dossier pour le moment.'));
  const exists = await api.exists(folders.map((f) => f.path));
  box.replaceChildren(...folders.map((f, i) =>
    el('div', { class: 'folder-row' },
      el('span', { class: `path${exists[i] ? '' : ' missing'}`, title: f.path }, (exists[i] ? '📁 ' : '⚠ ') + f.path),
      systemSelect(f.system || 'auto', async (v) => {
        f.system = v;
        state.config = await api.saveConfig({ romFolders: folders });
      }),
      el('button', { class: 'btn small danger', onclick: async () => {
        folders.splice(i, 1);
        state.config = await api.saveConfig({ romFolders: folders });
        renderFolders();
      } }, 'Retirer'))));
}

// Un onglet par émulateur (les entrées qui partagent le même exécutable, ex. les cœurs RetroArch, sont regroupées)
function emuGroups() {
  const m = new Map();
  for (const e of state.config.emulators) {
    const k = e.exe ? e.exe.toLowerCase() : e.id;
    if (!m.has(k)) m.set(k, []);
    m.get(k).push(e);
  }
  return [...m.values()];
}
const groupLabel = (g) => (g.length > 1 ? g[0].name.replace(/\s*\(.*\)$/, '') : g[0].name) || 'Sans nom';

function installedEntryFor(emu) {
  const exe = (emu.exe || '').toLowerCase();
  for (const [id, inst] of Object.entries(state.config.installed || {})) {
    if (inst.dir && exe.startsWith(inst.dir.toLowerCase())) return { id, inst };
  }
  return null;
}

async function renderEmulators() {
  const groups = emuGroups();
  if (state.tab !== 'general' && !groups.some((g) => g.some((e) => e.id === state.tab))) state.tab = 'general';
  const exists = await api.exists(groups.map((g) => g[0].exe));
  const deps = await api.missingDeps(groups.map((g) => g[0].id));
  const canImp = await api.canImport(groups.map((g) => g[0].id));

  $('#tabs').replaceChildren(
    el('button', { class: `tab${state.tab === 'general' ? ' active' : ''}`, role: 'tab', onclick: () => { state.tab = 'general'; renderEmulators(); } }, '⚙ Général'),
    ...groups.map((g, i) => el('button', {
      class: `tab${g.some((e) => e.id === state.tab) ? ' active' : ''}`,
      role: 'tab',
      'data-emu': g[0].id,
      onclick: () => { state.tab = g[0].id; renderEmulators(); },
    }, el('span', { class: `dot${!exists[i] ? ' ko' : deps[g[0].id]?.length ? ' warn' : ''}`, title: deps[g[0].id]?.length ? 'Fichiers requis manquants' : '' }), el('span', { class: 'lbl' }, groupLabel(g)))));

  $('#pane-general').classList.toggle('hidden', state.tab !== 'general');
  $('#pane-emu').classList.toggle('hidden', state.tab === 'general');
  if (state.tab === 'general') return;
  const gi = groups.findIndex((g) => g.some((e) => e.id === state.tab));
  renderEmuPane(groups[gi], exists[gi], deps[groups[gi][0].id] || [], !!canImp[groups[gi][0].id] && !!installedEntryFor(groups[gi][0]));
}

// ---------- Import des réglages d'un autre émulateur ----------
// state.importUI = { targetId, sourceDir, plan, use: {id: bool}, replace: {id: bool} }
function fmtSize(bytes) {
  return bytes >= 1048576 ? `${(bytes / 1048576).toFixed(1)} Mo` : `${Math.max(1, Math.round(bytes / 1024))} Ko`;
}

async function startImport(targetId, sourceDir) {
  const plan = await api.planImport(targetId, sourceDir);
  if (!plan.ok) {
    state.importUI = null;
    toast(plan.error, 'error', 9000);
    return renderEmulators();
  }
  state.tab = targetId;
  state.importUI = {
    targetId, sourceDir, plan,
    use: Object.fromEntries(plan.items.map((i) => [i.id, i.files.new + i.files.diff > 0])),
    replace: {},
  };
  renderEmulators();
}

function importPanel(ui) {
  const { plan } = ui;
  const anything = plan.items.some((i) => ui.use[i.id]);
  return el('div', { class: 'import-box' },
    el('h3', { class: 'emu-sub' }, 'Importer les réglages et sauvegardes'),
    el('p', { class: 'hint' }, 'Depuis : ', el('code', {}, plan.srcRoot), ' → vers : ', el('code', {}, plan.destRoot),
      '. Ferme les deux émulateurs avant d’importer. Rien n’est écrasé sans que tu le coches ; un fichier remplacé est gardé en « .bak-launcher ».'),
    ...plan.items.map((i) => {
      const f = i.files;
      const parts = [];
      if (f.new) parts.push(`${f.new} nouveau(x)`);
      if (f.diff) parts.push(`${f.diff} différent(s)`);
      if (f.same) parts.push(`${f.same} identique(s)`);
      return el('div', { class: 'import-row' },
        el('label', { class: 'check' },
          el('input', { type: 'checkbox', checked: !!ui.use[i.id], onchange: (e) => { ui.use[i.id] = e.target.checked; renderEmulators(); } }),
          el('strong', {}, i.label)),
        el('span', { class: 'dest' }, `${parts.join(' · ') || 'rien à importer'}${f.bytes ? ` · ${fmtSize(f.bytes)}` : ''}`),
        f.diff ? el('label', { class: 'check' },
          el('input', { type: 'checkbox', checked: !!ui.replace[i.id], onchange: (e) => { ui.replace[i.id] = e.target.checked; } }),
          'Remplacer les différents') : el('span', {}));
    }),
    el('div', { class: 'emu-actions' },
      el('button', { class: 'btn primary', disabled: !anything, onclick: runImport }, 'Importer la sélection'),
      el('button', { class: 'btn', onclick: () => { state.importUI = null; renderEmulators(); } }, 'Annuler')));
}

async function runImport() {
  const ui = state.importUI;
  if (!ui) return;
  const ids = ui.plan.items.filter((i) => ui.use[i.id]).map((i) => i.id);
  const replaceIds = ids.filter((id) => ui.replace[id]);
  const r = await api.applyImport(ui.targetId, ui.sourceDir, ids, replaceIds);
  if (!r.ok) return toast(r.error, 'error', 9000);
  state.importUI = null;
  const msg = `${r.copied} fichier(s) importé(s)${r.replaced ? `, ${r.replaced} remplacé(s) (anciens gardés en .bak-launcher)` : ''}${r.skipped ? `, ${r.skipped} ignoré(s)` : ''}`;
  toast(r.failed.length ? `${msg} · échecs : ${r.failed.map((x) => x.file).join(', ')}` : msg, r.failed.length ? 'error' : 'ok', 9000);
  renderEmulators();
}

/** Émulateur déjà installé par le launcher : pas de doublon, ses réglages vont dans l'installé. */
async function importIfInstalled(emu) {
  const { result, config } = await api.importIfInstalled(emu.id);
  state.config = config;
  if (!result) return false;
  state.tab = result.into.id;
  toast(`${result.into.name} est déjà installé par le launcher : tes réglages y ont été importés (pas de doublon). Aperçu de l'import de ses réglages et sauvegardes ci-dessous.`, 'ok', 9000);
  if (result.fromDir) await startImport(result.into.id, result.fromDir);
  else renderEmulators();
  return true;
}

function renderEmuPane(group, found, missing = [], canImportHere = false) {
  const pane = $('#pane-emu');
  const emus = state.config.emulators;
  const edit = async (id, patch) => { state.config = await api.updateEmulator(id, patch); };
  const first = group[0];

  const cards = group.map((emu) => {
    const exeInput = el('input', { value: emu.exe, placeholder: 'C:\\Emulateurs\\…\\emulateur.exe', oninput: (e) => edit(emu.id, { exe: e.target.value }), onchange: () => importIfInstalled(emu) });
    const chips = el('div', { class: 'chips' }, state.systems.map((s) => {
      const on = emu.systems.includes(s.id);
      return el('button', {
        class: `chip${on ? ' on' : ''}`,
        style: on ? `background:${s.color}` : '',
        onclick: async () => {
          state.config = await api.updateEmulator(emu.id, { systems: on ? emu.systems.filter((x) => x !== s.id) : [...emu.systems, s.id] });
          renderEmulators();
        },
      }, s.name);
    }));
    return el('div', { class: 'emu' },
      el('div', { class: 'emu-head' },
        el('input', { class: 'name', value: emu.name, oninput: (e) => {
          emu.name = e.target.value; // aperçu local de l'onglet
          edit(emu.id, { name: e.target.value });
          const t = document.querySelector(`.tab[data-emu="${first.id}"] .lbl`);
          if (t) t.textContent = groupLabel(group);
        } }),
        el('button', { class: 'btn small danger', onclick: async () => {
          state.config = await api.removeEmulator(emu.id);
          renderEmulators();
        } }, 'Supprimer')),
      el('div', { class: 'emu-grid' },
        el('label', {}, 'Exécutable'), exeInput,
        el('button', { class: 'btn small', onclick: async () => {
          const p = await api.pickExe();
          if (!p) return;
          state.config = await api.updateEmulator(emu.id, { exe: p });
          if (!(await importIfInstalled(emu))) renderEmulators();
        } }, 'Parcourir…'),
        el('label', {}, 'Arguments'),
        el('input', { value: emu.args, oninput: (e) => edit(emu.id, { args: e.target.value }) }),
        el('span', {}),
        el('label', {}, 'Consoles'), chips));
  });

  // Version installée (si l'émulateur vient du catalogue)
  const cat = installedEntryFor(first);
  const catEntry = cat && state.catalog.find((c) => c.id === cat.id);

  // Émulateur par défaut, pour les consoles de cet onglet gérées par plusieurs émulateurs
  const sysIds = [...new Set(group.flatMap((e) => e.systems))];
  const defaultRows = state.systems
    .filter((s) => sysIds.includes(s.id))
    .map((s) => ({ s, list: emus.filter((e) => e.systems.includes(s.id)) }))
    .filter((r) => r.list.length > 1)
    .map(({ s, list }) => el('div', { class: 'default-row' },
      el('span', {}, s.name),
      el('select', { onchange: async (e) => {
        state.config = await api.setDefault(s.id, e.target.value);
      } },
        el('option', { value: '' }, 'Demander à chaque fois'),
        list.map((e) => el('option', { value: e.id, selected: state.config.defaults[s.id] === e.id }, e.name)))));

  pane.replaceChildren(el('div', { class: 'panel' },
    el('div', { class: 'panel-head' },
      el('h2', {}, groupLabel(group)),
      el('span', { class: `status ${found ? 'ok' : 'ko'}` }, found ? '✓ trouvé' : '✗ exécutable introuvable'),
      el('button', { class: 'btn small danger', style: 'margin-left:auto', onclick: () => removeEmulatorGroup(group) }, "🗑 Supprimer l'émulateur")),
    cat ? el('div', { class: 'emu-install' },
      el('span', { title: cat.inst.dir }, `Installé par le launcher — version ${cat.inst.version}`),
      catEntry ? el('button', { class: 'btn small', disabled: installs.busy.has(cat.id), onclick: () => installOne(cat.id) }, installs.busy.has(cat.id) ? 'En cours…' : 'Mettre à jour') : null) : null,
    ...missing.map((m) => el('div', { class: 'dep-warn' },
      el('strong', {}, `⚠ ${m.label} manquant`), ` — ${m.why}.`,
      el('div', { class: 'dep-path' }, m.how || `À placer dans : ${m.dest}`),
      el('button', { class: 'btn small', onclick: () => showView('extras') }, '📦 Ajouter depuis un dossier…'))),
    ...(canImportHere ? [state.importUI?.targetId === first.id
      ? importPanel(state.importUI)
      : el('div', { class: 'emu-actions' }, el('button', { class: 'btn', onclick: async () => {
          const p = await api.pickFolder(`Dossier de l'autre ${groupLabel(group)} (celui de son exécutable)`);
          if (p) startImport(first.id, p);
        } }, '📥 Importer les réglages d\'un autre émulateur…'))] : []),
    el('div', { class: 'emu-actions' },
      el('button', { class: 'btn primary', disabled: !found, onclick: async () => {
        const r = await api.openEmulator(first.id);
        if (!r.ok) toast(r.error, 'error');
      } }, "▶ Ouvrir l'émulateur (ses propres réglages)")),
    el('p', { class: 'hint' }, 'Arguments : ', el('code', {}, '{rom}'), ' chemin de la ROM · ', el('code', {}, '{romdir}'), ' son dossier · ',
      el('code', {}, '{romname}'), ' nom sans extension · ', el('code', {}, '{emudir}'), " dossier de l'émulateur."),
    ...cards,
    defaultRows.length ? el('h3', { class: 'emu-sub' }, 'Émulateur par défaut') : null,
    ...defaultRows));
}

async function removeEmulatorGroup(group) {
  const label = groupLabel(group);
  const cat = installedEntryFor(group[0]);
  if (!confirm(`Retirer « ${label} » du launcher ?
Ses réglages dans le launcher (arguments, consoles) seront perdus.`)) return;
  const deleteFiles = !!cat && confirm(`« ${label} » a été installé par le launcher dans :
${cat.inst.dir}

Supprimer aussi ses fichiers (programme, réglages et sauvegardes de l'émulateur) ?

OK = tout supprimer · Annuler = garder les fichiers sur le disque`);
  const res = await api.removeEmulatorAll(group.map((e) => e.id), cat?.id, deleteFiles);
  state.config = res.config;
  state.tab = 'general';
  toast(res.filesError ? `${label} retiré, mais fichiers non supprimés : ${res.filesError}` : `${label} supprimé`, res.filesError ? 'error' : 'ok');
  renderEmulators();
  renderCatalog();
}

// ---------- Émulateurs fournis ----------
const installs = { busy: new Set(), progress: {}, updates: {} }; // updates: id -> { latest, upToDate } | { error }

async function checkUpdates(force = false) {
  const ids = Object.keys(state.config.installed || {});
  if (force) ids.forEach((id) => delete installs.updates[id]);
  if (!ids.length) return;
  renderCatalog();
  Object.assign(installs.updates, await api.checkUpdates(force));
  renderUpdateBadge();
  if (!inSettings()) return;
  renderCatalog();
}

/** Pastille sur « Réglages » : nombre d'émulateurs installés qui ont une nouvelle version. */
function renderUpdateBadge() {
  const installed = state.config.installed || {};
  const names = Object.keys(installed).filter((id) => installs.updates[id]?.latest && installs.updates[id].upToDate === false)
    .map((id) => state.catalog.find((c) => c.id === id)?.name || id);
  const badge = $('#update-badge');
  badge.textContent = String(names.length);
  badge.classList.toggle('hidden', !names.length);
  badge.title = names.length ? `Mise à jour disponible : ${names.join(', ')}` : '';
  return names;
}

/** Émulateurs à installer ou à mettre à jour (utilisé par « Tout installer ») */
function pendingInstalls() {
  const installed = state.config.installed || {};
  return state.catalog.filter((c) => !installed[c.id] || (installs.updates[c.id]?.latest && !installs.updates[c.id].upToDate));
}

function fmtMo(bytes) {
  return `${(bytes / 1048576).toFixed(1)} Mo`;
}

function progressLabel(p) {
  if (!p) return '';
  return p.total ? `${p.phase} — ${fmtMo(p.done)} / ${fmtMo(p.total)}` : p.phase;
}

function renderCatalog() {
  $('#install-root').textContent = state.config.installRoot;
  const installed = state.config.installed || {};
  // Bouton global : n'apparaît que s'il reste quelque chose à installer ou mettre à jour
  const pending = pendingInstalls();
  const missing = pending.filter((c) => !installed[c.id]).length;
  const btnAll = $('#btn-install-all');
  btnAll.classList.toggle('hidden', pending.length === 0 || installs.busy.size > 0);
  btnAll.textContent = missing ? '⬇ Tout installer' : `⬇ Tout mettre à jour (${pending.length})`;

  $('#catalog').replaceChildren(...state.catalog.map((c) => {
    const inst = installed[c.id];
    const busy = installs.busy.has(c.id);
    const p = installs.progress[c.id];
    const u = installs.updates[c.id];

    // État + bouton selon la situation
    let status = null;
    let action = null;
    if (busy) {
      action = el('button', { class: 'btn small', disabled: true }, 'En cours…');
    } else if (!inst) {
      action = el('button', { class: 'btn small primary', onclick: () => installOne(c.id) }, 'Installer');
    } else if (!u) {
      status = el('span', { class: 'status', title: inst.dir }, `${inst.version} · vérification…`);
    } else if (u.error) {
      status = el('span', { class: 'status ko', title: u.error }, `${inst.version} · vérification impossible`);
      action = el('button', { class: 'btn small', onclick: () => checkUpdates(true) }, 'Réessayer');
    } else if (u.upToDate) {
      status = el('span', { class: 'status ok', title: inst.dir }, `✓ À jour · ${inst.version}`);
    } else {
      status = el('span', { class: 'status warn', title: inst.dir }, `${inst.version} → ${u.latest.version}`);
      action = el('button', { class: 'btn small primary', onclick: () => installOne(c.id) }, 'Mettre à jour');
    }

    return el('div', { class: 'cat', 'data-id': c.id },
      el('div', { class: 'cat-head' }, el('strong', {}, c.name), status),
      el('div', { class: 'tags' }, c.systems.map((id) => {
        const s = state.sysById[id];
        return el('span', { class: 'tag', style: `background:${s?.color || '#444'}` }, s?.name || id);
      })),
      c.note ? el('div', { class: 'note' }, c.note) : null,
      c.bios ? el('div', { class: 'bios' }, `⚠ ${c.bios}`) : null,
      el('div', { class: 'cat-foot' },
        busy
          ? el('div', { class: 'progress' },
              el('div', { class: 'bar' }, el('div', { class: `fill${p?.pct == null ? ' indeterminate' : ''}`, style: p?.pct != null ? `width:${p.pct}%` : '' })),
              el('div', { class: 'label' }, progressLabel(p) || 'Préparation…'))
          : null,
        action));
  }));
}

api.onInstallProgress((p) => {
  installs.progress[p.id] = p;
  const card = document.querySelector(`.cat[data-id="${p.id}"]`);
  const fill = card?.querySelector('.fill');
  if (!fill) return;
  fill.classList.toggle('indeterminate', p.pct == null);
  fill.style.width = p.pct == null ? '' : `${p.pct}%`;
  card.querySelector('.label').textContent = progressLabel(p);
});

async function installOne(id) {
  if (installs.busy.has(id)) return;
  const entry = state.catalog.find((c) => c.id === id);
  installs.busy.add(id);
  delete installs.progress[id];
  renderCatalog();
  const res = await api.install(id);
  installs.busy.delete(id);
  if (res.ok) {
    state.config = res.config;
    installs.updates[id] = { latest: { version: res.version }, upToDate: true };
    renderUpdateBadge();
    toast(`${entry.name} ${res.version} installé${res.added.length ? ` : ${res.added.map((e) => e.name).join(', ')}` : ' (mis à jour)'}`, 'ok', 6000);
    raToast(res.ra);
    renderEmulators();
  } else {
    toast(`${entry.name} : ${res.error}`, 'error');
  }
  renderCatalog();
  return res.ok;
}

$('#btn-install-all').onclick = async () => {
  const todo = pendingInstalls();
  if (!todo.length) return toast('Tous les émulateurs sont installés et à jour.');
  toast(`Installation / mise à jour de ${todo.length} émulateur(s), un par un…`);
  for (const c of todo) await installOne(c.id);
};

$('#btn-install-root').onclick = async () => {
  const p = await api.pickFolder("Où installer les émulateurs ?");
  if (!p) return;
  state.config = await api.saveConfig({ installRoot: p });
  renderCatalog();
};

async function renderRetro() {
  const s = await api.raStatus();
  $('#ra-user').value = s.user;
  $('#ra-key').value = '';
  $('#ra-key').placeholder = s.hasKey ? '•••••• (enregistrée, laisse vide pour la garder)' : 'Clé API';
  renderRaConnect(await api.raConnectStatus());
}

// ---------- Compte RetroAchievements des émulateurs ----------
const RA_EMU_STATUS = {
  connected: ['ok', '✓ connecté'],
  already: ['ok', '✓ connecté'],
  noconfig: ['', 'sera connecté après sa 1re ouverture'],
  running: ['warn', 'ouvert : sera connecté une fois fermé'],
  error: ['ko', '✗ erreur'],
};

function renderRaConnect(s) {
  $('#ra-connect-form').classList.toggle('hidden', s.connected);
  $('#ra-connected').classList.toggle('hidden', !s.connected);
  $('#ra-c-who').textContent = s.connected ? `Connecté en tant que ${s.user}` : '';
  if (!s.connected && !$('#ra-c-user').value) $('#ra-c-user').value = s.user || $('#ra-user').value;
  $('#ra-emus').replaceChildren(...(s.connected ? s.emulators || [] : []).map((e) => {
    const [cls, label] = RA_EMU_STATUS[e.status] || ['', e.status];
    return el('li', { title: e.error || '' }, el('strong', {}, e.name), el('span', { class: `status ${cls}` }, label));
  }));
}

/** Après l'ajout ou l'installation d'émulateurs : dit lesquels viennent d'être connectés au compte. */
function raToast(list) {
  const done = (list || []).filter((e) => e.status === 'connected').map((e) => e.name);
  if (done.length) toast(`Compte RetroAchievements connecté dans : ${done.join(', ')}`, 'ok', 6000);
}

$('#ra-connect').onclick = async () => {
  const msg = $('#ra-c-msg');
  const pass = $('#ra-c-pass');
  msg.className = 'status';
  msg.textContent = 'Connexion…';
  const r = await api.raConnect($('#ra-c-user').value, pass.value);
  pass.value = ''; // le mot de passe ne reste pas dans la page
  if (!r.ok) {
    msg.className = 'status ko';
    msg.textContent = `✗ ${r.error}`;
    return;
  }
  msg.textContent = '';
  renderRaConnect({ connected: true, user: r.user, emulators: r.emulators });
  const n = r.emulators.filter((e) => ['connected', 'already'].includes(e.status)).length;
  toast(`RetroAchievements : ${r.user} connecté dans ${n} émulateur${n > 1 ? 's' : ''}.`, 'ok', 6000);
};
$('#ra-c-pass').onkeydown = (e) => { if (e.key === 'Enter') $('#ra-connect').click(); };
$('#ra-disconnect').onclick = async () => {
  await api.raDisconnect();
  renderRaConnect(await api.raConnectStatus());
  toast('Compte retiré du launcher. Les émulateurs restent connectés : déconnecte-les dans leurs réglages si besoin.', 'info', 8000);
};

$('#ra-save').onclick = async () => {
  const msg = $('#ra-msg');
  msg.className = 'status';
  msg.textContent = 'Vérification…';
  const r = await api.raSave($('#ra-user').value, $('#ra-key').value);
  await renderRetro();
  msg.className = `status ${r.ok ? 'ok' : 'ko'}`;
  msg.textContent = r.cleared ? 'Compte retiré.' : r.ok ? `✓ Connecté : ${r.user}` : `✗ ${r.error}`;
};

// ---------- Sauvegardes : export / import ----------
async function runSaves(button, call, describe) {
  const msg = $('#saves-msg');
  const buttons = [$('#btn-saves-export'), $('#btn-saves-import')];
  buttons.forEach((b) => (b.disabled = true));
  msg.className = 'status';
  msg.textContent = 'En cours…';
  try {
    const r = await call();
    if (r.canceled) { msg.textContent = ''; return; }
    msg.className = `status ${r.ok ? 'ok' : 'ko'}`;
    msg.textContent = r.ok ? describe(r) : `✗ ${r.error}`;
    if (r.skipped?.length) console.info('Sauvegardes non importées :', r.skipped);
  } finally {
    buttons.forEach((b) => (b.disabled = false));
  }
}
$('#btn-saves-export').onclick = () => runSaves('export', () => api.exportSaves(), (r) =>
  `✓ ${r.files} fichier${r.files > 1 ? 's' : ''} exporté${r.files > 1 ? 's' : ''} (${r.games} jeu${r.games > 1 ? 'x' : ''}) dans ${r.file}`);
$('#btn-saves-import').onclick = () => runSaves('import', () => api.importSaves(), (r) => {
  const parts = [`${r.placed + r.replaced} importé${r.placed + r.replaced > 1 ? 's' : ''}`];
  if (r.replaced) parts.push(`${r.replaced} remplacé${r.replaced > 1 ? 's' : ''} (ancien gardé en .bak-launcher)`);
  if (r.same) parts.push(`${r.same} déjà identique${r.same > 1 ? 's' : ''}`);
  if (r.skipped.length) parts.push(`${r.skipped.length} ignoré${r.skipped.length > 1 ? 's' : ''} : ${r.skipped.slice(0, 3).map((s) => `${s.name} (${s.reason})`).join(' ; ')}${r.skipped.length > 3 ? '…' : ''}`);
  return (r.skipped.length && !r.placed && !r.replaced ? '✗ ' : '✓ ') + parts.join(' · ');
});

// ---------- Base de jaquettes ----------
async function renderCovers() {
  const { built, total, running } = await api.coversInfo();
  const btn = $('#btn-covers');
  btn.disabled = running;
  btn.textContent = built ? '⟳ Mettre à jour' : '⬇ Télécharger';
  if (running) return;
  const msg = $('#covers-msg');
  msg.className = `status ${built >= total ? 'ok' : ''}`;
  msg.textContent = built ? `${built}/${total} consoles téléchargées.` : 'Pas encore téléchargée.';
}
api.onCoversProgress((p) => {
  const msg = $('#covers-msg');
  msg.className = 'status';
  msg.textContent = `${p.done}/${p.total} consoles · ${p.system} : ${p.text}`;
});
$('#btn-covers').onclick = async () => {
  const btn = $('#btn-covers');
  const msg = $('#covers-msg');
  btn.disabled = true;
  msg.className = 'status';
  msg.textContent = 'Démarrage…';
  const r = await api.buildCovers();
  btn.disabled = false;
  msg.className = `status ${r.ok ? 'ok' : 'ko'}`;
  msg.textContent = r.ok ? `✓ Base de jaquettes prête (${r.built} consoles).` : `✗ ${r.error}`;
  btn.textContent = r.built ? '⟳ Mettre à jour' : '⬇ Télécharger';
  rescan(true);
};

function renderSettings() {
  renderCovers();
  renderRetro();
  renderFolders();
  renderCatalog();
  checkUpdates();
  renderEmulators();
}

// ---------- BIOS & clés ----------
const ex = { folder: null, items: [] };
const EX_STATUS = {
  new: ['ok', '✓ sera ajouté'],
  same: ['', 'déjà présent'],
  exists: ['warn', '⚠ existe déjà (différent, non écrasé)'],
  'no-emulator': ['ko', '✗ émulateur absent'],
  manual: ['warn', 'à installer depuis l\'émulateur'],
};

function renderExtras() {
  $('#ex-folder').textContent = ex.folder || '';
  const box = $('#ex-list');
  if (!ex.folder) return box.replaceChildren();
  // Ce qui est déjà en place (identique) n'est pas affiché
  const todo = ex.items.filter((i) => i.status !== 'same');
  if (!ex.items.length) {
    box.replaceChildren(el('div', { class: 'none' }, 'Aucun BIOS ni clé reconnu dans ce dossier.'));
  } else if (!todo.length) {
    box.replaceChildren(el('div', { class: 'none' }, `✓ Tout est déjà en place (${ex.items.length} fichier(s) déjà ajouté(s)).`));
  } else {
    box.replaceChildren(...todo.map((it) => el('div', { class: 'ex-row' },
      el('span', { title: it.src }, `${it.name} · ${it.label}`),
      el('span', { class: 'dest', title: it.dest || '' }, it.status === 'manual' ? `→ ${it.emulator} : ${it.how}` : it.emulator ? `→ ${it.emulator} : ${it.dest}` : `→ ajoute d'abord ${it.wanted} dans les réglages`),
      el('span', { class: `status ${EX_STATUS[it.status][0]}` }, EX_STATUS[it.status][1]))));
  }
  $('#ex-apply').classList.toggle('hidden', !ex.items.some((i) => i.status === 'new'));
}

async function scanExtras(folder) {
  const r = await api.scanExtras(folder);
  if (!r.ok) return toast(r.error, 'error');
  ex.folder = folder;
  ex.items = r.items;
  renderExtras();
}

$('#ex-pick').onclick = async () => {
  const p = await api.pickFolder('Dossier contenant tes BIOS et clés');
  if (p) scanExtras(p);
};
$('#ex-apply').onclick = async () => {
  const btn = $('#ex-apply');
  btn.disabled = true;
  btn.textContent = 'Copie en cours… (un firmware peut prendre une minute)';
  const r = await api.applyExtras(ex.folder);
  btn.disabled = false;
  btn.textContent = 'Ajouter';
  if (!r.ok) return toast(r.error, 'error');
  if (r.copied.length) toast(`${r.copied.length} fichier(s) ajouté(s)`, 'ok', 6000);
  if (r.failed.length) toast(`Échec : ${r.failed.map((f) => `${f.name} (${f.error})`).join(', ')}`, 'error');
  scanExtras(ex.folder);
};

// ---------- Déchiffreur Azahar ----------
const dec = { input: null, busy: false, keys: null };

function fmtGo(bytes) {
  return bytes >= 1073741824 ? `${(bytes / 1073741824).toFixed(2)} Go` : fmtMo(bytes);
}

async function renderDecrypt() {
  const info = await api.decryptInfo();
  dec.keys = info.keys;
  const keys = $('#dec-keys');
  keys.className = `status ${info.keys ? 'ok' : 'ko'}`;
  keys.textContent = info.keys ? `✓ ${info.keys}` : '✗ aes_keys.txt introuvable';
  keys.title = info.keys || '';

  const sel = $('#dec-folder');
  const prev = sel.value;
  sel.replaceChildren(...(info.folders.length
    ? info.folders.map((f) => el('option', { value: f.path, selected: f.path === prev }, f.path))
    : [el('option', { value: '' }, 'Aucun dossier de ROMs : ajoutes-en un dans les réglages')]));
  updateDecryptButton();
}

function setDecryptInput(p) {
  if (!p) return;
  dec.input = p;
  $('#dec-file').textContent = p;
  $('#dec-drop').classList.add('filled');
  updateDecryptButton();
}

function updateDecryptButton() {
  $('#dec-run').disabled = dec.busy || !dec.input || !$('#dec-folder').value || !dec.keys;
}

api.onDecryptProgress((p) => {
  $('#dec-fill').style.width = `${p.pct.toFixed(1)}%`;
  $('#dec-label').textContent = `Déchiffrement — ${fmtGo(p.done)} / ${fmtGo(p.total)} (${Math.floor(p.pct)} %)`;
});

async function runDecrypt() {
  if (dec.busy) return;
  dec.busy = true;
  updateDecryptButton();
  $('#dec-progress').classList.remove('hidden');
  $('#dec-fill').style.width = '0%';
  $('#dec-label').textContent = 'Analyse de la ROM…';
  const res = await api.decrypt(dec.input, $('#dec-folder').value);
  dec.busy = false;
  $('#dec-progress').classList.add('hidden');
  updateDecryptButton();
  if (!res.ok) return toast(res.error, 'error');
  toast(res.alreadyClear
    ? `Cette ROM n'était pas chiffrée : copiée telle quelle dans ${res.output}`
    : `✓ ROM déchiffrée et ajoutée : ${res.output}`, 'ok', 8000);
  dec.input = null;
  $('#dec-file').textContent = 'Glisse une ROM ici ou clique pour la choisir…';
  $('#dec-drop').classList.remove('filled');
  updateDecryptButton();
  rescan(true);
}

$('#dec-drop').onclick = async () => setDecryptInput(await api.pickRom3ds());
$('#dec-drop').onkeydown = (e) => { if (e.key === 'Enter' || e.key === ' ') { e.preventDefault(); $('#dec-drop').click(); } };
$('#dec-drop').ondragover = (e) => { e.preventDefault(); $('#dec-drop').classList.add('over'); };
$('#dec-drop').ondragleave = () => $('#dec-drop').classList.remove('over');
$('#dec-drop').ondrop = (e) => {
  e.preventDefault();
  $('#dec-drop').classList.remove('over');
  const f = e.dataTransfer.files[0];
  if (f) setDecryptInput(api.pathForFile(f));
};
$('#dec-folder').onchange = updateDecryptButton;
$('#dec-pick-keys').onclick = async () => { if (await api.pickKeys()) renderDecrypt(); };
$('#dec-run').onclick = runDecrypt;

// ---------- Vues ----------
function showView(name) {
  if (name !== 'settings') state.view = name;
  $('#view-library').classList.toggle('hidden', state.view !== 'library');
  $('#view-game').classList.toggle('hidden', state.view !== 'game');
  $('#view-decrypt').classList.toggle('hidden', state.view !== 'decrypt');
  $('#view-shop').classList.toggle('hidden', state.view !== 'shop');
  $('#view-extras').classList.toggle('hidden', state.view !== 'extras');
  $('#view-settings').classList.toggle('hidden', name !== 'settings');
  $('#btn-settings').classList.toggle('active', name === 'settings');
  $('#btn-decrypt').classList.toggle('active', state.view === 'decrypt' && name !== 'settings');
  $('#btn-shop').classList.toggle('active', state.view === 'shop' && name !== 'settings');
  $('#btn-extras').classList.toggle('active', state.view === 'extras' && name !== 'settings');
  if (name === 'settings') renderSettings();
  if (name === 'game') renderGamePage();
  if (name === 'decrypt') renderDecrypt();
  if (name === 'extras') { if (ex.folder) scanExtras(ex.folder); else renderExtras(); }
  renderNav();
}
const inSettings = () => !$('#view-settings').classList.contains('hidden');

// ---------- Clavier ----------
function move(dx, dy) {
  if (inSettings() || state.view !== 'library' || !$('#modal').classList.contains('hidden')) return;
  select(state.selected + dx + dy * gridColumns());
}
function cycleSystem(dir) {
  const ids = ['all', 'favorites', 'recent', ...state.systems.filter((s) => state.games.some((g) => g.system === s.id)).map((s) => s.id)];
  const i = ids.indexOf(state.filter);
  setFilter(ids[(i + dir + ids.length) % ids.length]);
}

document.addEventListener('keydown', (e) => {
  const typing = e.target.matches('input, select, textarea');
  if (e.key === 'Escape') {
    if (!$('#ctx').classList.contains('hidden')) return hideCtx();
    if (helpOpen()) return closeHelp();
    if (cheatsOpen()) return closeCheats();
    if (modsOpen()) return closeMods();
    if (!$('#rename-modal').classList.contains('hidden')) return $('#rename-cancel').click();
    if (!$('#modal').classList.contains('hidden')) return $('#modal-cancel').click();
    if (inSettings()) return endSettings();
    if (typing) { e.target.blur(); return; }
    if (state.view === 'game') return closeGame();
  }
  if (cheatsOpen() || modsOpen()) return;
  if (helpOpen()) { if (e.key === '?') { e.preventDefault(); closeHelp(); } return; }
  if (e.key === '?' && !typing && !e.ctrlKey && !e.metaKey && !e.altKey && $('#modal').classList.contains('hidden') && $('#rename-modal').classList.contains('hidden')) { e.preventDefault(); return openHelp(); }
  if (!$('#ident-modal').classList.contains('hidden')) return; // fenêtre « Ce n'est pas le bon jeu ? » ouverte
  if (state.view === 'game' && !inSettings() && !typing && $('#modal').classList.contains('hidden') && $('#rename-modal').classList.contains('hidden')) {
    if (e.key === 'Backspace') { e.preventDefault(); return closeGame(); }
    if (e.key === 'Enter' && !e.target.matches('button')) { e.preventDefault(); return launchGame(gameByPath(state.gamePath)); }
    return;
  }
  if (inSettings() || state.view !== 'library') return;
  if (e.key === '/' && !typing) { e.preventDefault(); $('#search').focus(); return; }
  if (typing && e.target.id !== 'search') return;
  if ((e.key === 'r' || e.key === 'R') && !typing && !e.ctrlKey && !e.metaKey && !e.altKey) { randomGame(); return; }
  if ((e.key === 'f' || e.key === 'F') && !typing && !e.ctrlKey && !e.metaKey && state.visible[state.selected]) { toggleFavorite(state.visible[state.selected]); return; }
  const map = { ArrowLeft: [-1, 0], ArrowRight: [1, 0], ArrowUp: [0, -1], ArrowDown: [0, 1] };
  if (map[e.key] && !(typing && ['ArrowLeft', 'ArrowRight'].includes(e.key))) {
    e.preventDefault();
    if (typing) e.target.blur();
    move(...map[e.key]);
  } else if (e.key === 'Enter' && state.visible[state.selected]) {
    e.preventDefault();
    launchGame(state.visible[state.selected]);
  } else if (e.key === 'PageDown') { e.preventDefault(); cycleSystem(1); }
  else if (e.key === 'PageUp') { e.preventDefault(); cycleSystem(-1); }
});

// ---------- Aide : raccourcis ----------
const HELP = [
  ['Bibliothèque', [
    [['←', '↑', '↓', '→'], 'Naviguer dans la grille'],
    [['Entrée'], 'Lancer le jeu sélectionné'],
    [['/'], 'Rechercher un jeu'],
    [['F'], 'Ajouter ou retirer des favoris'],
    [['R'], 'Jeu au hasard dans la liste'],
    [['Page ↑', 'Page ↓'], 'Console précédente / suivante'],
    [['Clic droit'], 'Menu du jeu (nom, image, collections…)'],
  ]],
  ['Page d’un jeu', [
    [['Entrée'], 'Jouer'],
    [['Échap'], 'Retour à la bibliothèque'],
    [['Retour'], 'Retour à la bibliothèque'],
  ]],
  ['Partout', [
    [['?'], 'Afficher cette aide'],
    [['Échap'], 'Fermer une fenêtre'],
    [['F11'], 'Plein écran'],
  ]],
  ['Manette', [
    [['Croix', 'Stick'], 'Naviguer'],
    [['A'], 'Lancer / valider'],
    [['B'], 'Retour / annuler'],
    [['LB', 'RB'], 'Console précédente / suivante'],
  ]],
];
const helpOpen = () => !$('#help-modal').classList.contains('hidden');
function openHelp() {
  $('#help-body').replaceChildren(...HELP.map(([title, rows]) => el('section', { class: 'help-group' },
    el('h3', {}, title),
    ...rows.map(([keys, label]) => el('div', { class: 'help-row' }, el('span', {}, label), el('span', { class: 'keys' }, keys.map((k) => el('kbd', {}, k))))))));
  $('#help-modal').classList.remove('hidden');
  $('#help-close').focus();
}
function closeHelp() {
  $('#help-modal').classList.add('hidden');
}

// ---------- Manette (A = lancer, croix/stick = naviguer, LB/RB = console) ----------
const pad = { prev: {}, nextRepeat: 0 };
function pollGamepad(t) {
  const gp = [...(navigator.getGamepads?.() || [])].find(Boolean);
  if (gp && document.hasFocus()) {
    const b = (i) => !!gp.buttons[i]?.pressed;
    const pressed = (i) => b(i) && !pad.prev[i];
    if (helpOpen()) { // aide ouverte : B ferme, rien d'autre ne réagit
      if (pressed(1) || pressed(0)) closeHelp();
      pad.prev = Object.fromEntries(gp.buttons.map((x, i) => [i, x.pressed]));
      return requestAnimationFrame(pollGamepad);
    }
    if (state.versionPicker) { // fenêtre de choix de la version : haut / bas, A = jouer, B = annuler
      const vp = state.versionPicker;
      if (pressed(12)) vp.move(-1);
      if (pressed(13)) vp.move(1);
      if (pressed(0)) vp.ok(); else if (pressed(1)) vp.cancel();
      pad.prev = Object.fromEntries(gp.buttons.map((x, i) => [i, x.pressed]));
      return requestAnimationFrame(pollGamepad);
    }
    const dir = [
      (b(15) || gp.axes[0] > 0.6 ? 1 : 0) - (b(14) || gp.axes[0] < -0.6 ? 1 : 0),
      (b(13) || gp.axes[1] > 0.6 ? 1 : 0) - (b(12) || gp.axes[1] < -0.6 ? 1 : 0),
    ];
    if (dir[0] || dir[1]) {
      if (t >= pad.nextRepeat) {
        move(dir[0], dir[0] ? 0 : dir[1]);
        pad.nextRepeat = t + (pad.held ? 110 : 350);
        pad.held = true;
      }
    } else pad.held = false, pad.nextRepeat = 0;
    if (pressed(0)) {
      if (cheatsOpen() || modsOpen()) { /* rien : A ne lance pas le jeu derrière la fenêtre des triches / des mods */ }
      else if (!$('#modal').classList.contains('hidden')) $('#modal-choices button')?.click();
      else if (!inSettings() && state.view === 'library' && state.visible[state.selected]) launchGame(state.visible[state.selected]);
      else if (!inSettings() && state.view === 'game') launchGame(gameByPath(state.gamePath));
    }
    if (pressed(1)) {
      if (cheatsOpen()) closeCheats();
      else if (modsOpen()) closeMods();
      else if (!$('#modal').classList.contains('hidden')) $('#modal-cancel').click();
      else if (!inSettings() && state.view === 'game') closeGame();
    }
    if (pressed(4)) cycleSystem(-1);
    if (pressed(5)) cycleSystem(1);
    pad.prev = Object.fromEntries(gp.buttons.map((x, i) => [i, x.pressed]));
  }
  requestAnimationFrame(pollGamepad);
}

// ---------- Shop : ROMs d'un serveur ----------
const shop = {
  roms: [],
  status: new Map(), // id -> { phase: 'queued'|'download'|'done'|'error', pct?, error? }
  chosen: new Map(), // id -> console choisie à la main (quand le serveur ne permet pas de la deviner)
  search: '',
  system: 'all',
  loading: false,
};
const SHOP_LIMIT = 400;

function fmtSize(n) {
  if (!Number.isFinite(n)) return '';
  const u = ['o', 'Ko', 'Mo', 'Go'];
  let i = 0;
  while (n >= 1024 && i < u.length - 1) { n /= 1024; i++; }
  return `${n >= 10 || i === 0 ? Math.round(n) : n.toFixed(1)} ${u[i]}`;
}

/** Fichiers déjà dans la bibliothèque (même nom de fichier) */
function shopOwned() {
  return new Set((state.rawGames || []).map((g) => g.file.toLowerCase()));
}

async function shopLoad(e) {
  e?.preventDefault();
  const url = $('#shop-url').value.trim();
  if (!url || shop.loading) return;
  shop.loading = true;
  $('#shop-load').disabled = true;
  $('#shop-load').textContent = 'Lecture du serveur…';
  try {
    const r = await api.shopList(url);
    if (!r.ok) {
      toast(r.error, 'error');
      return;
    }
    state.config.shopUrl = url;
    shop.roms = r.roms;
    shop.status.clear();
    shop.chosen.clear();
    shop.system = 'all';
    if (!r.roms.length) toast('Aucune ROM trouvée à cette adresse.', 'error');
    else if (r.truncated) toast('Serveur très gros : seule une partie des dossiers a été parcourue.', 'info', 7000);
    renderShopTools();
    renderShop();
  } finally {
    shop.loading = false;
    $('#shop-load').disabled = false;
    $('#shop-load').textContent = 'Afficher les ROMs';
  }
}

function renderShopTools() {
  $('#shop-tools').classList.toggle('hidden', !shop.roms.length);
  const counts = new Map();
  for (const r of shop.roms) counts.set(r.system || '?', (counts.get(r.system || '?') || 0) + 1);
  const sel = $('#shop-system');
  sel.replaceChildren(
    el('option', { value: 'all' }, `Toutes les consoles (${shop.roms.length})`),
    ...state.systems.filter((s) => counts.has(s.id)).map((s) => el('option', { value: s.id }, `${s.name} (${counts.get(s.id)})`)),
  );
  if (counts.has('?')) sel.append(el('option', { value: '?' }, `Console inconnue (${counts.get('?')})`));
  sel.value = shop.system;
}

function renderShop() {
  const list = $('#shop-list');
  if (!shop.roms.length) return;
  const owned = shopOwned();
  const q = shop.search.toLowerCase();
  const rows = shop.roms.filter((r) => (shop.system === 'all' || (r.system || '?') === shop.system)
    && (!q || r.name.toLowerCase().includes(q) || r.file.toLowerCase().includes(q)));
  $('#shop-count').textContent = `${rows.length} ROM${rows.length > 1 ? 's' : ''}`;
  if (!rows.length) {
    list.replaceChildren(el('p', { class: 'hint shop-none' }, 'Aucune ROM ne correspond.'));
    return;
  }
  list.replaceChildren(...rows.slice(0, SHOP_LIMIT).map((r) => shopRow(r, owned)));
  if (rows.length > SHOP_LIMIT) list.append(el('p', { class: 'hint shop-none' }, `… et ${rows.length - SHOP_LIMIT} autres : affine la recherche.`));
}

function shopRow(rom, owned) {
  const st = shop.status.get(rom.id);
  const system = shop.chosen.get(rom.id) || rom.system;
  const sys = state.sysById[system];
  const have = owned.has(rom.file.toLowerCase()) || st?.phase === 'done';

  let consoleCell;
  if (rom.system) {
    consoleCell = el('span', { class: 'shop-sys', style: `--c:${sys.color}` }, sys.name);
  } else {
    // Le serveur ne dit pas la console (.zip à la racine...) : on la demande
    consoleCell = el('select', { class: 'shop-pick', title: 'Console de ce jeu', onchange: (e) => { shop.chosen.set(rom.id, e.target.value); renderShop(); } },
      el('option', { value: '' }, 'Console ?'),
      ...state.systems.filter((s) => s.ext.concat(s.shared).includes(rom.file.slice(rom.file.lastIndexOf('.')).toLowerCase()))
        .map((s) => el('option', { value: s.id, selected: s.id === system }, s.name)));
  }

  let action;
  if (have) action = el('span', { class: 'shop-done' }, '✓ Dans tes jeux');
  else if (st?.phase === 'queued') action = el('span', { class: 'shop-wait' }, 'En attente…');
  else if (st?.phase === 'download') {
    action = el('div', { class: 'shop-progress', title: st.total ? `${fmtSize(st.done)} / ${fmtSize(st.total)}` : '' },
      el('div', { class: 'bar', style: `width:${st.pct ?? 0}%` }),
      el('span', {}, st.pct != null ? `${st.pct} %` : fmtSize(st.done)));
  } else {
    action = el('button', {
      class: `btn small ${st?.phase === 'error' ? 'danger' : 'primary'}`,
      disabled: !system,
      title: !system ? 'Choisis d\'abord la console' : st?.error || '',
      onclick: () => shopInstall(rom),
    }, st?.phase === 'error' ? 'Réessayer' : 'Installer');
  }

  return el('div', { class: 'shop-row', 'data-id': rom.id },
    el('div', { class: 'shop-name' },
      el('strong', {}, rom.name),
      el('small', {}, rom.dir ? `${rom.dir}/${rom.file}` : rom.file)),
    consoleCell,
    el('span', { class: 'shop-size' }, fmtSize(rom.size)),
    el('div', { class: 'shop-action' }, action));
}

async function shopInstall(rom) {
  const system = shop.chosen.get(rom.id) || rom.system;
  shop.status.set(rom.id, { phase: 'queued' });
  renderShop();
  const r = await api.shopInstall(rom, system);
  if (!r.ok) {
    shop.status.set(rom.id, { phase: 'error', error: r.error });
    toast(`${rom.name} : ${r.error}`, 'error');
  } else {
    shop.status.set(rom.id, { phase: 'done' });
    if (r.config) state.config = r.config;
    toast(r.skipped ? `${rom.name} était déjà dans ce dossier.` : `${rom.name} est installé dans tes jeux.`, 'ok');
    await rescan(true);
  }
  renderShop();
}

api.onShopProgress((p) => {
  const cur = shop.status.get(p.id);
  if (cur?.phase === 'done' || cur?.phase === 'error') return;
  shop.status.set(p.id, p);
  // Mise à jour de la ligne seule (pas de tout le tableau à chaque morceau reçu)
  const row = [...document.querySelectorAll('#shop-list .shop-row')].find((n) => n.dataset.id === p.id);
  const rom = shop.roms.find((r) => r.id === p.id);
  if (row && rom) row.replaceWith(shopRow(rom, shopOwned()));
});

$('#shop-form').onsubmit = shopLoad;
$('#shop-search').oninput = (e) => { shop.search = e.target.value; renderShop(); };
$('#shop-system').onchange = (e) => { shop.system = e.target.value; renderShop(); };

// ---------- Événements ----------
function endSettings() {
  showView(state.view);
  rescan(true);
}

$('#btn-decrypt').onclick = () => showView('decrypt');
$('#btn-shop').onclick = () => showView('shop');
$('#btn-extras').onclick = () => showView('extras');
$('#btn-help').onclick = openHelp;
$('#help-close').onclick = closeHelp;
$('#help-modal').addEventListener('click', (e) => { if (e.target.id === 'help-modal') closeHelp(); });
$('#btn-settings').onclick = () => showView('settings');
$('#btn-empty-settings').onclick = () => showView('settings');
$('#btn-back').onclick = endSettings;
$('#btn-refresh').onclick = () => rescan();
$('#search').oninput = (e) => { state.search = e.target.value; state.selected = 0; renderGrid(); };
$('#status-filter').onchange = (e) => { state.statusFilter = e.target.value; state.selected = 0; renderGrid(); };
$('#btn-random').onclick = randomGame;
$('#col-rename').onclick = renameCollection;
$('#col-delete').onclick = deleteCollection;
$('#sort').onchange = (e) => { state.sort = e.target.value; renderGrid(); };

$('#btn-add-folder').onclick = async () => {
  const p = await api.pickFolder('Choisir un dossier de ROMs');
  if (!p) return;
  const folders = state.config.romFolders;
  if (folders.some((f) => f.path.toLowerCase() === p.toLowerCase())) return toast('Ce dossier est déjà dans la liste.');
  folders.push({ path: p, system: 'auto' });
  state.config = await api.saveConfig({ romFolders: folders });
  renderFolders();
};

$('#btn-detect').onclick = async () => {
  const p = await api.pickFolder('Choisir le dossier qui contient tes émulateurs');
  if (!p) return;
  const { added, merged, ra, config } = await api.detectEmulators(p);
  state.config = config;
  raToast(ra);
  if (added.length) state.tab = added[0].id;
  else if (merged.length) state.tab = merged[0].intoId;
  const toImport = merged.find((m) => m.fromDir);
  const parts = [];
  if (added.length) parts.push(`${added.length} émulateur(s) ajouté(s) : ${added.map((e) => e.name).join(', ')}`);
  if (merged.length) parts.push(`déjà installé par le launcher (réglages importés, pas de doublon) : ${merged.map((m) => m.into).join(', ')}`);
  toast(parts.length ? parts.join(' · ') : 'Aucun nouvel émulateur reconnu dans ce dossier.', parts.length ? 'ok' : 'info', 7000);
  if (toImport) await startImport(toImport.intoId, toImport.fromDir);
  else renderEmulators();
};

$('#btn-add-emu').onclick = async () => {
  const { emulator, config } = await api.newEmulator();
  state.config = config;
  state.tab = emulator.id;
  await renderEmulators();
};

// ---------- Démarrage ----------
(async () => {
  const init = await api.init();
  state.config = init.config;
  state.systems = init.systems;
  state.sysById = Object.fromEntries(init.systems.map((s) => [s.id, s]));
  state.catalog = await api.catalog();
  $('#config-path').textContent = `Configuration enregistrée dans : ${init.configPath}`;
  $('#shop-url').value = state.config.shopUrl || '';
  await rescan(true);
  // Nouvelles versions des émulateurs : vérifié en arrière-plan, sans bloquer le démarrage
  api.checkUpdates(false).then((u) => {
    Object.assign(installs.updates, u);
    const names = renderUpdateBadge();
    if (names.length) toast(`Mise à jour disponible : ${names.join(', ')} (Réglages → Émulateurs fournis)`, 'info', 8000);
  }).catch(() => {});
  if (!state.config.romFolders.length || !state.config.emulators.length) showView('settings');
  $('#grid').focus();
  requestAnimationFrame(pollGamepad);
})();

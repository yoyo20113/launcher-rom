// Navigation sans écran tactile : flèches (clavier, croix d'une manette Bluetooth, télécommande Android TV)
// et manette (API Gamepad). On va à l'élément le plus proche dans la direction demandée.
//   A = valider · B = retour · LB / RB = console précédente / suivante · Y = favori
(function (root) {
  const SELECTOR = 'button:not([disabled]), select, input, [tabindex="0"]';
  const handlers = { back: () => false, shoulder: () => {}, fav: () => {} };

  const visible = (el) => {
    if (el.closest('.hidden')) return false;
    const r = el.getBoundingClientRect();
    return r.width > 0 && r.height > 0;
  };

  function layer() {
    const sheet = document.getElementById('sheet');
    return sheet && !sheet.classList.contains('hidden') ? sheet : document.body;
  }

  function move(dir) {
    const scope = layer();
    const items = [...scope.querySelectorAll(SELECTOR)].filter(visible);
    if (!items.length) return;
    const cur = document.activeElement;
    if (!cur || cur === document.body || !scope.contains(cur)) {
      (scope.querySelector('.card') || items[0]).focus();
      return;
    }
    const a = cur.getBoundingClientRect();
    const ax = a.left + a.width / 2;
    const ay = a.top + a.height / 2;
    let best = null;
    let bestScore = Infinity;
    for (const el of items) {
      if (el === cur) continue;
      const b = el.getBoundingClientRect();
      const bx = b.left + b.width / 2;
      const by = b.top + b.height / 2;
      const dx = bx - ax;
      const dy = by - ay;
      const main = dir === 'left' ? -dx : dir === 'right' ? dx : dir === 'up' ? -dy : dy;
      const cross = dir === 'left' || dir === 'right' ? Math.abs(dy) : Math.abs(dx);
      if (main <= 1) continue;
      const score = main + cross * 2.5;
      if (score < bestScore) { bestScore = score; best = el; }
    }
    if (best) {
      best.focus({ preventScroll: true });
      best.scrollIntoView({ block: 'nearest', inline: 'nearest', behavior: 'smooth' });
    }
  }

  const KEYS = { ArrowUp: 'up', ArrowDown: 'down', ArrowLeft: 'left', ArrowRight: 'right' };
  root.addEventListener('keydown', (e) => {
    const t = e.target;
    const typing = t && t.tagName === 'INPUT' && t.type !== 'checkbox';
    if (KEYS[e.key] && !(typing && (e.key === 'ArrowLeft' || e.key === 'ArrowRight')) && t?.tagName !== 'SELECT') {
      e.preventDefault();
      move(KEYS[e.key]);
    } else if (e.key === 'Enter' && t?.matches?.('[tabindex="0"]')) {
      e.preventDefault();
      t.click();
    } else if (e.key === 'PageUp' || e.key === 'PageDown') {
      e.preventDefault();
      handlers.shoulder(e.key === 'PageUp' ? -1 : 1);
    }
  });

  // ---- Manette ----
  const held = new Map(); // bouton -> { next: temps du prochain répété }
  const FIRST = 380;
  const REPEAT = 110;
  function press(id, now, fn, repeat) {
    const h = held.get(id);
    if (!h) { held.set(id, { next: now + FIRST }); fn(); }
    else if (repeat && now >= h.next) { h.next = now + REPEAT; fn(); }
  }

  function poll(now) {
    const pads = navigator.getGamepads ? [...navigator.getGamepads()].filter(Boolean) : [];
    if (!pads.length) { running = false; return; }
    if (document.hidden) { requestAnimationFrame(poll); return; }
    const down = new Set();
    for (const p of pads) {
      p.buttons.forEach((b, i) => { if (b.pressed) down.add(i); });
      const [x = 0, y = 0] = p.axes;
      if (y < -0.6) down.add(12);
      if (y > 0.6) down.add(13);
      if (x < -0.6) down.add(14);
      if (x > 0.6) down.add(15);
    }
    const actions = {
      12: [() => move('up'), true], 13: [() => move('down'), true],
      14: [() => move('left'), true], 15: [() => move('right'), true],
      0: [() => document.activeElement?.click?.(), false],
      1: [() => handlers.back(), false],
      3: [() => handlers.fav(), false],
      4: [() => handlers.shoulder(-1), false],
      5: [() => handlers.shoulder(1), false],
    };
    for (const [id, [fn, repeat]] of Object.entries(actions)) {
      if (down.has(Number(id))) press(id, now, fn, repeat);
      else held.delete(id);
    }
    requestAnimationFrame(poll);
  }
  let running = false;
  root.addEventListener('gamepadconnected', () => {
    if (!running) { running = true; requestAnimationFrame(poll); }
  });

  (root.LR = root.LR || {}).nav = {
    move,
    on(name, fn) { handlers[name] = fn; },
  };
})(window);

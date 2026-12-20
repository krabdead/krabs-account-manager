'use strict';
// Games page: drop sounds, live-drop toast, "Live drops" feed, screenshot gallery + lightbox.
(() => {
  const invoke = window.__TAURI__.core.invoke;
  const $ = (id) => document.getElementById(id);
  const el = (tag, cls, txt) => { const n = document.createElement(tag); if (cls) n.className = cls; if (txt != null) n.textContent = txt; return n; };
  const D = window.Drops;
  if (!D) return;
  const STAR = 'M12 3.5l2.6 5.3 5.9.9-4.3 4.1 1 5.8L12 16.9l-5.2 2.7 1-5.8L3.5 9.7l5.9-.9z';
  const head = (title, sub) => {
    const h = el('div', 'sch'), i = el('i', 'si'), d = el('div');
    i.setAttribute('aria-hidden', 'true');
    i.innerHTML = '<svg viewBox="0 0 24 24"><path d="' + STAR + '"/></svg>'; // static markup only
    d.append(el('h3', null, title), el('p', 'muted', sub));
    h.append(i, d);
    return h;
  };

  // ---- sounds ----
  let ac = null;
  const note = (t0, freq, dur, type, vol) => {
    const o = ac.createOscillator(), g = ac.createGain();
    o.type = type; o.frequency.value = freq;
    g.gain.setValueAtTime(0.0001, t0);
    g.gain.exponentialRampToValueAtTime(vol, t0 + 0.012);
    g.gain.exponentialRampToValueAtTime(0.0001, t0 + dur);
    o.connect(g).connect(ac.destination);
    o.start(t0); o.stop(t0 + dur + 0.02);
  };
  const SOUNDS = {
    chime: (t) => { note(t, 660, 0.25, 'sine', 0.16); note(t + 0.15, 880, 0.4, 'sine', 0.16); },
    bell: (t) => [[1, 0.18, 0.7], [2.4, 0.08, 0.45], [4.1, 0.04, 0.3]].forEach(([m, v, d]) => note(t, 520 * m, d, 'sine', v)),
    fanfare: (t) => [523, 659, 784, 1047].forEach((f, i) => note(t + i * 0.1, f, i === 3 ? 0.35 : 0.18, 'triangle', 0.16)),
    ping: (t) => note(t, 1760, 0.15, 'sine', 0.14),
  };
  D.play = (sound) => {
    const f = SOUNDS[sound];
    if (!f) return;
    try {
      ac = ac || new (window.AudioContext || window.webkitAudioContext)();
      if (ac.state === 'suspended') ac.resume().catch(() => {});
      f(ac.currentTime + 0.02);
    } catch { /* no audio device: ignore */ }
  };

  // ---- images ----
  const imgs = new Map(); // file -> Promise<data URL>; oldest dropped past 20 (each can be MBs)
  const getImg = async (file) => {
    let p = imgs.get(file);
    if (p) { imgs.delete(file); imgs.set(file, p); } // most recently used goes last
    else {
      p = invoke('drop_image', { file }).catch(() => { imgs.delete(file); return null; });
      imgs.set(file, p);
      while (imgs.size > 20) imgs.delete(imgs.keys().next().value);
    }
    return p;
  };

  // ---- lightbox ----
  let lb = null, lbList = [], lbI = 0, lbBack = null;
  const lbShow = async () => {
    const h = lbList[lbI];
    lb.img.removeAttribute('src');
    lb.img.alt = h.item;
    lb.cap.textContent = `${h.item} · ${h.name} · ${D.gameName(h.place_id)} · ${fmtWhen(h.ts)}`;
    const i = lbI, url = await getImg(h.shot);
    if (i !== lbI) return;
    if (url) lb.img.src = url; else lb.cap.textContent += ' · Screenshot not available (file missing).';
  };
  const lbMove = (d) => { lbI = (lbI + d + lbList.length) % lbList.length; lbShow(); };
  const lbClose = () => { lb.root.hidden = true; lbBack?.focus?.(); };
  const lbOpen = (list, i) => {
    if (!lb) {
      const root = el('div', 'gfLb'), box = el('div', 'gfLbBox'), img = el('img'), cap = el('p');
      root.setAttribute('role', 'dialog'); root.setAttribute('aria-modal', 'true'); root.setAttribute('aria-label', 'Screenshot');
      const mk = (txt, label, fn) => { const b = el('button', 'btn gfLbBtn', txt); b.setAttribute('aria-label', label); b.onclick = fn; return b; };
      const close = mk('×', 'Close', lbClose);
      box.append(img, cap);
      root.append(close, mk('‹', 'Previous', () => lbMove(-1)), box, mk('›', 'Next', () => lbMove(1)));
      root.tabIndex = -1;
      root.onclick = (e) => { if (e.target === root || e.target === box) lbClose(); };
      root.onkeydown = (e) => {
        if (e.key === 'Escape') { e.preventDefault(); e.stopPropagation(); lbClose(); }
        else if (e.key === 'ArrowLeft') lbMove(-1);
        else if (e.key === 'ArrowRight') lbMove(1);
        else if (e.key === 'Tab') { // keep focus inside
          const b = [...root.querySelectorAll('button')], k = b.indexOf(document.activeElement);
          e.preventDefault();
          b[(k + (e.shiftKey ? -1 : 1) + b.length) % b.length].focus();
        }
      };
      document.body.append(root);
      lb = { root, img, cap };
    }
    lbBack = document.activeElement; lbList = list; lbI = i;
    lb.root.hidden = false; lb.root.focus();
    lbShow();
  };

  // ---- Live drops feed ----
  let all = false, rows = [], ftok = 0;
  const feedBox = $('gcFeed'), shotBox = $('gcShots');
  const listEl = el('div', 'gl gfList'), emptyEl = el('p', 'muted gempty', 'No drops yet.');
  const toggle = el('button', 'chip');
  toggle.onclick = () => { all = !all; loadFeed(); };
  const hideEmpty = () => { emptyEl.hidden = rows.length > 0; };
  const rowEl = (h) => {
    const r = el('div', 'hrow gfRow'), tier = el('span', 'hk', h.tier || 'Drop'), c = D.color(h.tier);
    tier.style.color = c; tier.style.borderColor = c; tier.style.background = `color-mix(in srgb, ${c} 16%, transparent)`;
    const who = el('div', 'who');
    who.append(el('b', null, `${h.name} · ${D.gameName(h.place_id)}`), el('span', null, h.title ? `${h.item}: ${h.title}` : h.text ? `${h.item} — ${h.text}` : h.item));
    r.append(tier, who, el('time', null, fmtWhen(h.ts)));
    if (h.shot) {
      const b = el('button', 'btn gfThumb', '▣');
      b.setAttribute('aria-label', `View screenshot of ${h.item}`);
      b.onclick = () => lbOpen([h], 0);
      r.append(b);
    }
    return r;
  };
  const paintFeed = () => {
    toggle.textContent = all || D.sel == null ? 'All games' : 'This game';
    toggle.setAttribute('aria-label', `Showing ${toggle.textContent}. Click to switch.`);
    listEl.replaceChildren(...rows.map(rowEl));
    hideEmpty();
  };
  const loadFeed = async () => {
    if (!D.visible()) return;
    const tok = ++ftok;
    try {
      const r = await invoke('drop_feed', { limit: 50, placeId: all || D.sel == null ? null : D.sel });
      if (tok !== ftok) return;
      rows = r || [];
    } catch { return; }
    paintFeed();
  };
  const top = el('div', 'gfTop');
  top.append(head('Live drops', 'Newest rare drops across your accounts.'), toggle);
  feedBox.append(top, listEl, emptyEl);
  paintFeed();

  // ---- Screenshots ----
  let shots = [], shown = 24, stok = 0;
  const grid = el('div', 'gfGrid'), more = el('button', 'btn', 'Show more'), sEmpty = el('p', 'muted gempty', 'No screenshots for this game yet.');
  more.onclick = () => { shown += 24; paintShots(); };
  shotBox.append(head('Screenshots', 'Captured when a drop is found.'), grid, more, sEmpty);
  let io = null;
  const mkIo = () => ('IntersectionObserver' in window ? new IntersectionObserver((es) => es.forEach((e) => {
    if (!e.isIntersecting) return;
    io.unobserve(e.target);
    getImg(e.target.dataset.file).then((u) => { if (u) e.target.src = u; });
  }), { rootMargin: '200px' }) : null);
  const paintShots = () => {
    if (io) io.disconnect(); // old thumbs are replaced below; a fresh observer per paint, none while hidden
    io = mkIo();
    const part = shots.slice(0, shown);
    grid.replaceChildren(...part.map((h, i) => {
      const b = el('button', 'gfShot'), im = el('img');
      b.setAttribute('aria-label', `${h.item}, ${h.name}, ${fmtWhen(h.ts)}`);
      im.alt = ''; im.dataset.file = h.shot; im.loading = 'lazy';
      if (io) io.observe(im); else getImg(h.shot).then((u) => { if (u) im.src = u; });
      b.append(im, el('span', null, h.item));
      b.onclick = () => lbOpen(shots.slice(), i); // a copy: live drops unshift into shots
      return b;
    }));
    more.hidden = shots.length <= shown;
    sEmpty.hidden = shots.length > 0;
  };
  const loadShots = async () => {
    if (!D.visible()) return;
    const tok = ++stok;
    if (D.sel == null) { shots = []; shown = 24; return paintShots(); }
    try {
      const r = await invoke('drop_feed', { limit: 200, placeId: D.sel });
      if (tok !== stok) return;
      shots = (r || []).filter((h) => h.shot);
    } catch { return; }
    paintShots();
  };
  paintShots();

  // ---- reload + live events ----
  let lastSel;
  D.on((why) => {
    if (why === 'hide' && io) { io.disconnect(); io = null; }
    if (why === 'cfg') paintFeed(); // tier colours may have changed
    if (why === 'reset') { rows = []; shots = []; imgs.clear(); ftok++; stok++; if (lb) lb.root.hidden = true; paintFeed(); paintShots(); }
    if (why === 'sel' || why === 'show') {
      if (why === 'sel' || lastSel !== D.sel) shown = 24;
      lastSel = D.sel;
      loadFeed(); loadShots();
    }
  });
  window.__TAURI__.event.listen('drop', (ev) => {
    const h = ev.payload;
    if (!h) return;
    D.play(D.tier(h.tier)?.sound || 'chime');
    toast(`${h.item}${h.title ? ': ' + h.title : '!'} — ${h.name} in ${D.gameName(h.place_id)}`, 'ok', { label: 'View', fn: () => showPage('games') });
    const t = $('toasts').lastElementChild;
    if (t) { t.style.setProperty('--tier', D.color(h.tier)); t.classList.add('tiered'); }
    if (all || D.sel == null || D.sel === h.place_id) { rows.unshift(h); rows = rows.slice(0, 50); paintFeed(); }
    if (h.shot && D.sel === h.place_id) { shots.unshift(h); paintShots(); }
  });
})();

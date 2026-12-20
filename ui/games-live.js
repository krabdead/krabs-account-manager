'use strict';
// Games page, live windows: while the page is open, Roblox windows are docked into #gLive (like the Dashboard),
// so they stay drawn and the drop scan can read them. Leaving the page parks them again (undock_all).
// Uses app.js globals ($, invoke) and window.Drops (games.js).
window.GamesLive = (() => {
  const grid = $('glGrid');
  let on = false, poll = 0, layoutT = 0, passT = 0, sig = '', clients = [], busy = false;
  const live = () => clients.filter((c) => c.status !== 'closed');

  function render() {
    const cs = live(), n = cs.length;
    $('glEmpty').hidden = n > 0;
    const r = grid.getBoundingClientRect();
    let cols = Math.max(1, Math.round(Math.sqrt(n * (r.width || 1) / ((r.height || 1) * 1.33))));
    cols = Math.min(cols, Math.max(1, n));
    grid.style.gridTemplateColumns = `repeat(${cols},minmax(0,1fr))`;
    grid.style.gridTemplateRows = `repeat(${Math.max(1, Math.ceil(n / cols))},minmax(0,1fr))`;
    grid.replaceChildren(...cs.map((c) => {
      const t = document.createElement('div'), h = document.createElement('div'), b = document.createElement('div'), w = document.createElement('b');
      t.className = 'tile';
      t.dataset.pid = c.pid;
      h.className = 'th';
      w.textContent = c.display_name || c.name || 'Roblox';
      h.append(w);
      b.className = 'tbody';
      b.textContent = c.status === 'loading' ? 'Loading…' : '';
      t.append(h, b);
      return t;
    }));
    scheduleLayout();
    clearTimeout(passT); // second pass: frame borders read right after a restore can be stale
    passT = setTimeout(() => on && sendLayout(), 600);
  }

  // same rules as app.js sendLayout: Roblox won't go below a 802x631 frame, so small tiles grow to that,
  // centered and kept inside the panel (they may overlap each other, never the rest of the page)
  function sendLayout() {
    clearTimeout(layoutT);
    if (!on) return;
    // bounds = panel clipped to the viewport: a scrolled panel must not push a native window over the sidebar/titlebar
    const gr = grid.getBoundingClientRect(), vw = document.documentElement.clientWidth, vh = document.documentElement.clientHeight;
    const g = { left: Math.max(gr.left, 0), top: Math.max(gr.top, 0), right: Math.min(gr.right, vw), bottom: Math.min(gr.bottom, vh) };
    const dpr = window.devicePixelRatio || 1, MW = 802 / dpr, MH = 631 / dpr;
    const clamp = (v, lo, hi) => Math.max(lo, Math.min(v, hi));
    const tiles = clients.map((c) => {
      const r = grid.querySelector(`[data-pid="${c.pid}"] .tbody`)?.getBoundingClientRect();
      const visible = !!r && c.status !== 'closed' && r.width > 0 && r.height > 0 && r.bottom > g.top && r.top < g.bottom && r.right > g.left && r.left < g.right;
      if (!visible) return { pid: c.pid, x: 0, y: 0, w: 0, h: 0, visible };
      const w = Math.max(r.width, MW), h = Math.max(r.height, MH);
      const x = clamp(r.left - (w - r.width) / 2, g.left, g.right - w), y = clamp(r.top - (h - r.height) / 2, g.top, g.bottom - h);
      return { pid: c.pid, x: Math.round(x), y: Math.round(y), w: Math.round(w), h: Math.round(h), visible };
    });
    return invoke('dock_layout', { tiles }).catch(() => {});
  }
  const scheduleLayout = () => { clearTimeout(layoutT); layoutT = setTimeout(sendLayout, 100); };

  async function refresh() {
    if (!on || busy) return;
    busy = true;
    try {
      const c = await invoke('list_clients');
      const s = JSON.stringify(c.map((x) => [x.pid, x.status, x.name, x.display_name]));
      if (on) { clients = c; if (s !== sig) { sig = s; render(); } }
    } catch {} finally { busy = false; }
  }

  function start() {
    if (on || $('app').hidden || $('pgGames').hidden) return;
    on = true;
    refresh();
    poll = setInterval(refresh, 2000);
  }
  function stop() {
    if (!on) return;
    on = false;
    clearInterval(poll);
    clearTimeout(layoutT);
    clearTimeout(passT);
    sig = '';
    clients = [];
    grid.replaceChildren();
    invoke('undock_all').catch(() => {});
  }

  // Test scan: make sure this account's window is docked (not minimized), then give Roblox ~1 s to draw
  async function ready(userId) {
    if (!on) return;
    await refresh();
    const c = clients.find((x) => x.user_id === userId && x.status !== 'closed');
    if (!c) return;
    if (!grid.querySelector(`[data-pid="${c.pid}"]`)) { sig = ''; await refresh(); }
    await sendLayout();
    await new Promise((r) => setTimeout(r, 1000));
  }

  let size = ''; // re-render only on a real size change (no observer loop)
  new ResizeObserver(() => { const z = grid.clientWidth + 'x' + grid.clientHeight; if (on && z !== size) { size = z; render(); } }).observe(grid);
  Drops.on((r) => { if (r === 'show') start(); else if (r === 'hide' || r === 'reset') stop(); });
  window.addEventListener('resize', () => { if (on) scheduleLayout(); }); // panel can move without changing size
  document.addEventListener('scroll', () => { if (on) scheduleLayout(); }, true); // scrolling moves the panel under the native windows
  try {
    const ev = window.__TAURI__.event;
    ev.listen('window_hidden', stop).catch(() => {}); // tray: windows stay parked, scanning pauses
    ev.listen('window_shown', () => { if (Drops.visible()) start(); }).catch(() => {});
  } catch { /* no event bridge */ }

  // same hint on the Dashboard, so it's clear why drops pause on other pages / in the tray
  const hint = document.createElement('p');
  hint.className = 'glhint';
  hint.textContent = 'Drop detection needs the Dashboard or Games page open.';
  $('dGrid').before(hint);

  return { ready, start, stop };
})();

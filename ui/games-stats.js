'use strict';
// Games tab: "Drop stats" card (#gcStats). Reads Drops (games.js) + invoke('drop_stats').
(() => {
  const root = document.getElementById('gcStats');
  if (!root || !window.Drops) return;
  const invoke = window.__TAURI__.core.invoke;
  const el = (tag, cls, txt) => { const n = document.createElement(tag); if (cls) n.className = cls; if (txt != null) n.textContent = txt; return n; };

  const sub = el('p', 'muted');
  const si = el('div', 'si'); si.setAttribute('aria-hidden', 'true');
  si.innerHTML = '<svg viewBox="0 0 24 24"><path d="M4 20V10M10 20V4M16 20v-7M22 20H2"/></svg>'; // static icon, no data
  const hd = el('div', 'sch'), ht = el('div'); ht.append(el('h3', '', 'Drop stats'), sub); hd.append(si, ht);
  const body = el('div', 'gst');
  body.setAttribute('aria-live', 'polite');
  root.append(hd, body);

  const tile = (label, val, note) => {
    const t = el('div', 'gst-t'); t.append(el('b', '', val), el('span', 'muted', label));
    if (note) t.append(el('span', 'muted', note));
    return t;
  };
  // rows: [{name, count, color}]
  const list = (title, rows) => {
    const s = el('div', 'gst-l'); s.append(el('h4', '', title));
    const max = Math.max(1, ...rows.map((r) => r.count));
    const ul = el('ul'); ul.setAttribute('aria-label', title);
    for (const r of rows) {
      const li = el('li'), bar = el('i');
      bar.style.width = Math.max(2, (r.count / max) * 100) + '%'; bar.style.background = r.color;
      const tr = el('div', 'gst-b'); tr.append(bar);
      li.append(el('span', 'gst-n', r.name), el('span', 'gst-c', String(r.count)), tr);
      ul.append(li);
    }
    s.append(ul); return s;
  };

  let seq = 0;
  async function refresh() {
    const D = window.Drops, id = D.sel;
    sub.textContent = id == null ? 'Select a game.' : D.gameName(id);
    if (id == null) { body.replaceChildren(el('p', 'gempty muted', 'No drops for this game yet.')); return; }
    const my = ++seq;
    let s;
    try { s = await invoke('drop_stats', { placeId: id }); } catch (e) { if (my === seq) body.replaceChildren(el('p', 'gempty muted', 'Could not load stats.')); return; }
    if (my !== seq) return; // a newer refresh won
    if (!s || !s.total) { body.replaceChildren(el('p', 'gempty muted', 'No drops for this game yet.')); return; }
    const tc = (t) => (t ? D.color(t) : 'var(--dim)');
    const best = s.best ? (s.best.key || ('#' + s.best.user_id)) : '-';
    const tiles = el('div', 'gst-tiles');
    tiles.append(tile('Total', String(s.total)), tile('Last 24 h', String(s.last_24h)),
      tile('Per hour', (Number(s.per_hour) || 0).toFixed(1)), tile('Best account', best, s.best ? s.best.count + ' drops' : ''));
    const cols = el('div', 'gst-cols');
    if (s.per_tier.length) cols.append(list('By tier', s.per_tier.map((c) => ({ name: c.key || 'No tier', count: c.count, color: c.key ? D.color(c.key) : 'var(--dim)' }))));
    if (s.per_item.length) cols.append(list('By item', s.per_item.map((c) => ({ name: c.key, count: c.count, color: tc(c.tier) }))));
    if (s.per_account.length) cols.append(list('By account', s.per_account.slice(0, 8).map((c) => ({ name: c.key || ('#' + c.user_id), count: c.count, color: 'var(--acc)' }))));
    body.replaceChildren(tiles, cols);
  }

  let tm = 0;
  const later = () => { clearTimeout(tm); tm = setTimeout(() => { if (Drops.visible()) refresh(); }, 1000); };
  Drops.on((why) => { if (why === 'reset') { seq++; sub.textContent = 'Select a game.'; body.replaceChildren(el('p', 'gempty muted', 'No drops for this game yet.')); return; } if (why === 'sel' || why === 'show' || why === 'cfg') { if (Drops.visible()) refresh(); else sub.textContent = Drops.sel == null ? 'Select a game.' : Drops.gameName(Drops.sel); } });
  window.__TAURI__.event.listen('drop', later);
  if (Drops.visible()) refresh();
})();

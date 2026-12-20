'use strict';
// Playtime stats on the History page. Uses globals from app.js ($, invoke, gameCache, withImg).
(() => {
  const root = $('stats');
  const RANGES = [[7, '7 days'], [30, '30 days'], [null, 'All']];
  let days = 7, tok = 0;
  const hrs = (s) => (s >= 3600 ? (s / 3600).toFixed(s >= 36000 ? 0 : 1) + ' h' : Math.max(1, Math.round(s / 60)) + ' min');
  const el = (tag, cls, txt) => { const e = document.createElement(tag); if (cls) e.className = cls; if (txt != null) e.textContent = txt; return e; };

  function top8(rows) {
    rows = rows.filter((r) => r.secs > 0).sort((a, b) => b.secs - a.secs);
    const rest = rows.slice(8).reduce((n, r) => n + r.secs, 0);
    return rows.slice(0, 8).concat(rest ? [{ label: 'Other', secs: rest, other: true }] : []);
  }
  function chart(title, rows, fmt = hrs) {
    const box = el('div', 'stchart'), max = Math.max(...rows.map((r) => r.secs), 1);
    box.append(el('h3', '', title));
    for (const r of rows) {
      const row = el('div', 'strow' + (r.other ? ' other' : ''));
      const lab = el('span', 'stlab');
      if (r.place) { const i = el('i', 'gico'); withImg(i, gameCache.get(r.place)?.icon); lab.append(i); }
      lab.append(el('span', '', r.label));
      lab.title = r.label;
      const bar = el('span', 'stbar'), fill = el('i');
      fill.style.width = (r.secs / max * 100).toFixed(1) + '%';
      bar.append(fill);
      row.append(lab, bar, el('b', '', fmt(r.secs)));
      box.append(row);
    }
    return box;
  }
  async function load() {
    if ($('app').hidden || $('pgHist').hidden) return;
    const t = ++tok;
    let s;
    try { s = await invoke('playtime_stats', { days }); } catch { s = null; }
    if (t !== tok) return;
    const tabs = el('div', 'gbar');
    for (const [d, label] of RANGES) {
      const c = el('button', 'chip', label);
      c.type = 'button';
      c.setAttribute('aria-pressed', String(d === days));
      c.onclick = () => { days = d; load(); };
      tabs.append(c);
    }
    const head = el('div', 'sthead', '');
    head.append(el('h3', '', 'Playtime'), tabs);
    const d = s && s.drops, dropBox = el('div', 'stdrops');
    if (d && d.total > 0) { // games tab writes "drop" events; nothing shows until there are some
      const cnt = (n) => String(n), rows = (v) => top8(v.map(([label, secs]) => ({ label: label || 'Unknown', secs })));
      const big2 = el('div', 'sttotal');
      big2.append(el('b', '', String(d.total)), el('span', '', d.total === 1 ? 'drop' : 'drops'));
      const dc = el('div', 'stcharts');
      dc.append(chart('Drops by item', rows(d.by_keyword), cnt), chart('Drops by account', rows(d.by_account), cnt));
      dropBox.append(el('h3', '', 'Drops'), big2, dc);
    }
    if (!s || !s.total_secs) { root.replaceChildren(head, el('p', 'empty hempty', s ? 'No playtime yet. Launch an account to start tracking.' : 'Could not load stats.'), ...(dropBox.hasChildNodes() ? [dropBox] : [])); return; }
    const places = (s.by_game || []).map((g) => String(g.place_id)).filter((p) => !gameCache.has(p));
    if (places.length) { try { for (const g of await invoke('game_info', { places })) gameCache.set(String(g.place_id), g); } catch { /* names fall back to ids */ } if (t !== tok) return; }
    const acc = top8((s.by_account || []).map((a) => ({ label: a.name || String(a.user_id), secs: a.secs })));
    const gam = top8((s.by_game || []).map((g) => ({ place: String(g.place_id), label: gameCache.get(String(g.place_id))?.name || 'Place ' + g.place_id, secs: g.secs })));
    const big = el('div', 'sttotal');
    big.append(el('b', '', hrs(s.total_secs)), el('span', '', 'total playtime'));
    const charts = el('div', 'stcharts');
    charts.append(chart('By account', acc), chart('By game', gam));
    root.replaceChildren(head, big, charts, ...(dropBox.hasChildNodes() ? [dropBox] : []), el('p', 'muted', 'Based on the last 5000 history events; older playtime drops off.'));
  }
  // ---- export history as CSV (no secrets exist in history) ----
  const cell = (v) => {
    let s = String(v ?? '');
    if (/^[=+\-@\t\r]/.test(s)) s = "'" + s; // block spreadsheet formula injection
    return /[",\r\n]/.test(s) ? '"' + s.replace(/"/g, '""') + '"' : s;
  };
  const exp = el('button', 'btn', 'Export CSV');
  exp.type = 'button';
  exp.onclick = async () => {
    const rows = await run(exp, 'Exporting…', () => invoke('get_history', { limit: 5000 }));
    if (!rows) return;
    if (!rows.length) return toast('No history to export.', 'error');
    const lines = [['time', 'account', 'kind', 'detail', 'secs', 'place_id'].join(',')].concat(rows.map((h) => [
      new Date(h.ts * 1000).toLocaleString('sv-SE').replace(' ', 'T'), h.name, h.kind, h.detail, h.secs, h.place_id || '',
    ].map(cell).join(',')));
    const name = `krabs-history-${new Date().toLocaleDateString('en-CA')}.csv`;
    const path = await run(exp, 'Saving…', () => invoke('save_download', { name, text: '\ufeff' + lines.join('\r\n') + '\r\n' }));
    if (path) toast('History saved to ' + path, 'ok');
  };
  $('histClr').before(exp);

  new MutationObserver(load).observe($('pgHist'), { attributes: true, attributeFilter: ['hidden'] });
  document.addEventListener('histcleared', load);
  try { window.__TAURI__.event.listen('history', load); } catch { /* no event bridge */ }
})();

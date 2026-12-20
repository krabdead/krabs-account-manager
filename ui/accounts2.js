'use strict';
// Search, status filter and sort for the Accounts page. app.js calls Acc2.apply() from shown(),
// Acc2.after() at the end of render() and Acc2.status() after a status refresh.
window.Acc2 = (() => {
  const SORTS = { custom: 'Custom order', name: 'Name A–Z', group: 'Group', robux: 'Robux', online: 'Online first', recent: 'Recently played' };
  const FILTERS = { all: 'All', online: 'Online', ingame: 'In game', offline: 'Offline', expired: 'Login expired' };
  const ld = (k, ok, d) => { try { const v = localStorage.getItem('acc2.' + k); return Object.hasOwn(ok, v) ? v : d; } catch { return d; } };
  const st = { q: '', sort: ld('sort', SORTS, 'custom'), filter: ld('filter', FILTERS, 'all') };
  const expired = new Set(); // ids from the login_alerts event / expired_logins command
  let sig = '', loadedOnce = false;
  const played = new Map(); // user_id -> last launch/close unix secs (last_played command)

  function ago(ts) {
    const s = Math.max(0, Date.now() / 1000 - ts), u = [[60, 'just now'], [3600, 'm', 60], [86400, 'h', 3600], [2592000, 'd', 86400], [Infinity, 'mo', 2592000]].find((x) => s < x[0]);
    return u[2] ? Math.floor(s / u[2]) + u[1] + ' ago' : u[1];
  }
  function labels() { // one small muted line per card, re-added after each render
    document.querySelectorAll('#list .acc').forEach((row) => {
      const id = Number(row.querySelector('.ed')?.dataset.ed), t = played.get(id), sub = row.querySelector('.sub');
      if (!sub) return;
      let i = row.querySelector('.a2pl');
      if (!i) { i = document.createElement('i'); i.className = 'a2pl'; sub.append(i); }
      i.textContent = t ? 'Played ' + ago(t) : 'Never played';
    });
  }
  async function loadPlayed() {
    try {
      const m = await invoke('last_played');
      played.clear();
      for (const k in m) played.set(Number(k), m[k]);
    } catch { return; /* vault locked or backend not ready */ }
    if (!$('edPop').hidden) return labels(); // don't close an open edit popover
    status(); // re-renders only if the visible order changed
  }

  const stat = (a) => statusMap.get(a.user_id);
  const isExpired = (a) => expired.has(a.user_id) || (stat(a) && stat(a).cookie_ok === false);
  const pres = (a) => (isExpired(a) ? 'x' : (stat(a) || {}).presence);
  const rank = (a) => ({ ingame: 0, online: 1, instudio: 1 })[pres(a)] ?? 2;
  const lc = (s) => String(s || '').toLowerCase();
  const matchQ = (a) => !st.q || [a.name, a.display_name, a.group, a.note].some((v) => lc(v).includes(st.q));
  const matchF = (a) => ({
    all: true,
    online: ['online', 'ingame', 'instudio'].includes(pres(a)),
    ingame: pres(a) === 'ingame',
    offline: pres(a) === 'offline',
    expired: isExpired(a),
  })[st.filter];

  function apply(list) {
    const idx = new Map(accounts.map((a, i) => [a.user_id, i]));
    const cmp = {
      custom: () => 0,
      name: (a, b) => lc(a.display_name || a.name).localeCompare(lc(b.display_name || b.name)),
      group: (a, b) => (a.group ? 0 : 1) - (b.group ? 0 : 1) || lc(a.group).localeCompare(lc(b.group)),
      robux: (a, b) => ((stat(b) || {}).robux ?? -1) - ((stat(a) || {}).robux ?? -1),
      online: (a, b) => rank(a) - rank(b),
      recent: (a, b) => (played.get(b.user_id) || 0) - (played.get(a.user_id) || 0), // never played = 0, last
    }[st.sort];
    return list.filter((a) => matchQ(a) && matchF(a)).sort((a, b) => cmp(a, b) || idx.get(a.user_id) - idx.get(b.user_id));
  }
  const rerender = () => { try { localStorage.setItem('acc2.sort', st.sort); localStorage.setItem('acc2.filter', st.filter); } catch {} render(); };

  // ---- toolbar ----
  const bar = document.createElement('div');
  bar.className = 'a2bar';
  bar.setAttribute('role', 'search');
  const q = document.createElement('input');
  q.id = 'a2q';
  q.type = 'search';
  q.placeholder = 'Search  (Ctrl+F)';
  q.title = 'Search name, display name, group or note';
  q.setAttribute('aria-label', 'Search accounts');
  q.maxLength = 60;
  q.autocomplete = 'off';
  let qt = 0; // debounce: a full render per keystroke closes the edit popover and is slow
  q.oninput = () => { clearTimeout(qt); qt = setTimeout(() => { st.q = lc(q.value.trim()); render(); }, 120); };
  q.onkeydown = (e) => { if (e.key === 'Escape' && q.value) { e.stopPropagation(); q.value = ''; q.oninput(); } };
  const sel = document.createElement('select');
  sel.id = 'a2sort';
  sel.setAttribute('aria-label', 'Sort accounts');
  for (const [k, v] of Object.entries(SORTS)) sel.add(new Option(v, k));
  sel.value = st.sort;
  sel.onchange = () => { st.sort = sel.value; rerender(); };
  const chips = document.createElement('div');
  chips.className = 'a2chips';
  chips.setAttribute('role', 'group');
  chips.setAttribute('aria-label', 'Filter by status');
  const paintChips = () => chips.querySelectorAll('.chip').forEach((c) => c.setAttribute('aria-pressed', String(c.dataset.f === st.filter)));
  for (const [k, v] of Object.entries(FILTERS)) {
    const c = document.createElement('button');
    c.type = 'button';
    c.className = 'chip';
    c.dataset.f = k;
    c.textContent = v;
    c.onclick = () => { st.filter = k; paintChips(); rerender(); };
    chips.append(c);
  }
  paintChips();
  bar.append(q, sel, chips);
  $('gbar').before(bar);

  document.addEventListener('keydown', (e) => {
    if ((e.ctrlKey || e.metaKey) && !e.altKey && e.key.toLowerCase() === 'f' && !$('app').hidden && !$('pgAcc').hidden && !document.querySelector('.mback:not([hidden]),.upo:not([hidden])')) {
      e.preventDefault();
      q.focus();
      q.select();
    }
  });

  // ---- hooks ----
  function after() {
    labels();
    if (!loadedOnce) { loadedOnce = true; loadPlayed(); } // first render = vault unlocked
    const hidden = $('empty').hidden;
    if (!hidden && accounts.length && (st.q || st.filter !== 'all')) $('empty').textContent = 'No accounts match your search or filter.';
    const n = apply(accounts).length;
    if (accounts.length && (st.q || st.filter !== 'all')) $('accMeta').textContent = `${n} of ${accounts.length} shown · ${selected.size} selected`;
  }
  function status() { // re-render only if the visible set/order actually changed (keeps edit popover alive)
    const s = apply(accounts.filter((a) => !groupFilter || a.group === groupFilter)).map((a) => a.user_id).join();
    if (s !== sig && (st.filter !== 'all' || st.sort === 'robux' || st.sort === 'online' || st.sort === 'recent')) render();
    else after();
  }
  const sync = (ids) => { expired.clear(); (ids || []).forEach((i) => expired.add(Number(i))); status(); };
  const hookSig = () => { sig = apply(accounts.filter((a) => !groupFilter || a.group === groupFilter)).map((a) => a.user_id).join(); };
  const _status = status;
  // keep sig fresh after each render
  const _after = after;

  // login alerts: backend may not exist yet, so guard everything
  // loginalerts.js owns login_alerts / expired_logins and pushes the ids here via Acc2.sync

  new MutationObserver(() => { if (!$('pgAcc').hidden && !$('app').hidden) loadPlayed(); }).observe($('pgAcc'), { attributes: true, attributeFilter: ['hidden'] });
  try { window.__TAURI__.event.listen('history', () => { if (!$('pgAcc').hidden) loadPlayed(); }); } catch { /* no event bridge */ }

  const isCustom = () => st.sort === 'custom' && !st.q && st.filter === 'all';
  const reset = () => { played.clear(); loadedOnce = false; clearTimeout(qt); q.value = ''; st.q = ''; }; // on lock
  return { apply, after: () => { _after(); hookSig(); }, status: _status, sync, isCustom, reset };
})();

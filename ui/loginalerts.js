'use strict';
// Expired-login alerts: banner, nav dot, per-card badge + "Log in again". Loaded after app.js (uses its globals).
(() => {
  let expired = new Set();
  let loaded = false;

  const banner = document.createElement('div');
  banner.className = 'lax-banner';
  banner.setAttribute('role', 'alert');
  banner.hidden = true;
  const msg = document.createElement('span');
  const fix = document.createElement('button');
  fix.className = 'btn';
  fix.type = 'button';
  fix.textContent = 'Fix';
  fix.onclick = () => showPage('acc');
  const x = document.createElement('button');
  x.className = 'lax-x';
  x.type = 'button';
  x.textContent = '×';
  x.setAttribute('aria-label', 'Dismiss');
  let dismissedFor = ''; // banner stays hidden until the expired set changes
  x.onclick = () => { dismissedFor = key(); paint(); };
  banner.append(msg, fix, x);

  const dot = document.createElement('i');
  dot.className = 'lax-dot';
  dot.hidden = true;

  const key = () => [...expired].sort().join(',');

  function decorate() {
    document.querySelectorAll('#list .acc').forEach((row) => {
      const id = Number(row.querySelector('.ed')?.dataset.ed);
      const has = row.querySelector('.lax-badge');
      if (!expired.has(id)) return has?.remove(), row.querySelector('.lax-btn')?.remove();
      if (has) return;
      const b = document.createElement('i');
      b.className = 'lax-badge';
      b.textContent = 'Login expired';
      row.querySelector('.sub')?.append(b);
      const r = document.createElement('button');
      r.className = 'btn lax-btn';
      r.type = 'button';
      r.textContent = 'Log in again';
      r.onclick = (e) => { e.stopPropagation(); relogin(id, r); };
      row.querySelector('.acts')?.prepend(r);
    });
  }

  function paint() {
    const n = expired.size;
    dot.hidden = !n;
    dot.textContent = n;
    banner.hidden = !n || dismissedFor === key();
    msg.textContent = n === 1 ? '1 account needs to log in again' : n + ' accounts need to log in again';
    decorate();
  }

  function set(ids) {
    expired = new Set((ids || []).map(Number));
    paint();
    window.Acc2?.sync([...expired]);
  }

  async function relogin(userId, btn) {
    const a = await run(btn, 'Waiting for login…', () => invoke('relogin', { userId }));
    if (!a) return; // run() already toasted the error
    const i = accounts.findIndex((o) => o.user_id === a.user_id);
    if (i >= 0) accounts[i] = a;
    toast('Logged in again as ' + (a.display_name || a.name), 'ok');
    statusMap.delete(a.user_id); // old cookie_ok=false would keep the badge/filter up until the next refresh
    render();
    refreshStatus();
    set([...expired].filter((i) => i !== userId));
  }

  async function load() {
    try { set(await invoke('expired_logins')); loaded = true; } catch (_) { /* backend not ready or vault locked */ }
  }

  document.addEventListener('DOMContentLoaded', () => {
    $('navAcc').append(dot);
    document.querySelector('.main').prepend(banner);
    // list re-renders wipe our badges; re-add. First render also means the vault is unlocked, so load then.
    new MutationObserver(() => { decorate(); if (!loaded) load(); }).observe($('list'), { childList: true });
    try { window.__TAURI__.event.listen('login_alerts', (e) => set(e.payload)); } catch (_) { /* no events */ }
    load();
    document.addEventListener('visibilitychange', () => { if (!document.hidden && loaded) load(); });
  });
})();

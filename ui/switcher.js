'use strict';
// Mini switcher bar: one round button per running Roblox client. Every backend call is optional (missing command = ignored).
(() => {
  const T = window.__TAURI__;
  const call = async (cmd, args) => { try { return await T.core.invoke(cmd, args); } catch { return undefined; } };
  const THEMES = ['obsidian', 'crimson', 'ocean', 'emerald', 'gold'];
  const list = document.getElementById('list');
  const avatars = new Map(); // userId -> url | null (null = looked up, none)
  let clients = [], lastKey = '', lastW = 0;

  async function theme() {
    const s = await call('get_settings'); if (!s) return;
    document.body.dataset.theme = THEMES.includes(s.theme) ? s.theme : 'obsidian';
    document.body.toggleAttribute('data-darker', !!s.darker);
  }

  async function loadAvatars() {
    const ids = [...new Set(clients.map((c) => c.user_id).filter((id) => id && !avatars.has(id)))];
    if (!ids.length) return;
    const r = await call('avatars', { userIds: ids });
    if (!Array.isArray(r)) return; // failed call: don't cache "none", retry next poll
    const m = new Map(r.map(([id, u]) => [Number(id), u])); // Rust returns [[id, url], ...]
    ids.forEach((id) => avatars.set(id, m.get(Number(id)) || null));
  }

  const label = (c) => `${c.display_name || c.name || 'Roblox'} (${c.status})`;
  const initials = (c) => (c.display_name || c.name || '?').trim().slice(0, 2).toUpperCase();

  function render() {
    const key = JSON.stringify(clients.map((c) => [c.pid, c.status, c.display_name, avatars.get(c.user_id)]));
    if (key === lastKey) return;
    lastKey = key;
    list.replaceChildren();
    if (!clients.length) {
      const p = document.createElement('span'); p.className = 'none'; p.textContent = 'No Roblox running'; list.append(p);
    }
    clients.forEach((c, i) => {
      const b = document.createElement('button');
      b.type = 'button'; b.className = 'cb' + (c.status === 'loading' ? ' loading' : '');
      b.title = b.ariaLabel = label(c) + (i < 9 ? ` - key ${i + 1}` : '');
      const url = avatars.get(c.user_id);
      if (url) { const im = document.createElement('img'); im.alt = ''; im.src = url; im.onerror = () => im.remove(); b.append(im); }
      const ini = document.createElement('span'); ini.className = 'ini'; ini.textContent = initials(c); b.prepend(ini);
      const d = document.createElement('i'); d.className = 'dot'; b.append(d);
      b.onclick = () => call('focus_client', { pid: c.pid });
      list.append(b);
    });
    // grip 18 + tools 56 + gaps/padding 38 + buttons 48 each (or text)
    const w = Math.round(Math.min(900, Math.max(160, 112 + (clients.length ? clients.length * 48 : 130))));
    if (w !== lastW) { lastW = w; call('switcher_resize', { width: w }); }
  }

  async function poll() {
    const r = await call('list_clients');
    if (Array.isArray(r)) clients = r.filter((c) => c.status !== 'closed');
    await loadAvatars();
    render();
  }

  document.getElementById('openApp').onclick = () => call('show_main');
  document.getElementById('closeBar').onclick = () => call('toggle_switcher');
  document.addEventListener('keydown', (e) => {
    if (e.ctrlKey || e.altKey || e.metaKey || !/^[1-9]$/.test(e.key)) return;
    const c = clients[+e.key - 1]; if (c) call('focus_client', { pid: c.pid });
  });

  theme(); poll();
  setInterval(poll, 2000);
  setInterval(theme, 10000);
})();

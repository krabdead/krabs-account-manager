'use strict';
// Games page: watched games + keywords, live rare-drop feed, per-account OCR test scan.
// Uses app.js globals (settings, saveSettings, toast, showPage, applySettings, placeIdOf, withImg, fmtWhen, HKIND).
(() => {
  const invoke = window.__TAURI__.core.invoke;
  const $ = (id) => document.getElementById(id);
  const el = (tag, cls, txt) => { const n = document.createElement(tag); if (cls) n.className = cls; if (txt != null) n.textContent = txt; return n; };
  const mkBtn = (txt) => { const b = el('button', 'btn'); b.append(el('span', 'lbl', txt)); return b; };
  const watches = () => settings.game_watches || [];
  const info = new Map(); // place id -> {name, icon}
  let feed = [], poll = 0, scanOut = new Map(); // user id -> OCR text or error

  HKIND.drop = ['Drop', 'M12 3.5l2.6 5.3 5.9.9-4.3 4.1 1 5.8L12 16.9l-5.2 2.7 1-5.8L3.5 9.7l5.9-.9z', 'ok'];

  // ---- page switching: wrap app.js showPage so every nav hides/shows this page too ----
  const baseShow = showPage;
  showPage = (p) => {
    baseShow(p === 'games' ? 'none' : p);
    const on = p === 'games';
    $('pgGames').hidden = !on;
    $('navGames').classList.toggle('active', on);
    on ? $('navGames').setAttribute('aria-current', 'page') : $('navGames').removeAttribute('aria-current');
    clearInterval(poll);
    if (on) { render(); loadFeed(); loadClients(); poll = setInterval(loadClients, 3000); }
  };
  $('navGames').onclick = () => showPage('games');
  const baseApply = applySettings;
  applySettings = () => { baseApply(); if (!$('pgGames').hidden) render(); };

  // rebuild a list, then put keyboard focus back on the control with the same data-k
  const keep = (box, nodes) => {
    const k = box.contains(document.activeElement) ? document.activeElement.dataset.k : null;
    box.replaceChildren(...nodes);
    if (k) box.querySelector(`[data-k="${CSS.escape(k)}"]`)?.focus();
  };
  const at = (l, id) => l.find((x) => x.place_id === id) || { keywords: [] }; // by id: the list on disk may differ from the one rendered
  const save = (btn, edit, msg) => saveSettings(btn, 'Saving…', (c) => ({ ...c, game_watches: edit((c.game_watches || []).map((w) => ({ ...w, keywords: [...w.keywords] }))) }), msg);

  async function loadInfo() {
    const need = watches().map((w) => String(w.place_id)).filter((p) => !info.has(p));
    if (!need.length) return;
    need.forEach((p) => info.set(p, null));
    try { for (const g of await invoke('game_info', { places: need })) info.set(String(g.place_id), g); } catch { need.forEach((p) => info.delete(p)); return; }
    render();
  }
  const gameName = (id) => { const w = watches().find((x) => x.place_id === id); return w ? w.name : (info.get(String(id)) || {}).name || 'Place ' + id; };

  // ---- watched games ----
  function render() {
    const ws = watches();
    $('gwEmpty').hidden = ws.length > 0;
    keep($('gwList'), ws.map((w) => {
      const card = el('div', 'gw'), head = el('div', 'gwh'), ic = el('i', 'gico lg'), who = el('div', 'who');
      const g = info.get(String(w.place_id));
      if (g) withImg(ic, g.icon);
      who.append(el('b', '', w.name || (g && g.name) || 'Place ' + w.place_id), el('span', '', String(w.place_id)));
      const sw = el('label', 'sw'), cb = el('input'), knob = el('i', 'knob'), lab = el('span', 'vh', 'Watch ' + w.name);
      cb.type = 'checkbox';
      cb.checked = w.enabled;
      cb.dataset.k = 'on' + w.place_id;
      cb.onchange = async () => { if (!(await save(null, (l) => (at(l, w.place_id).enabled = cb.checked, l)))) cb.checked = !cb.checked; };
      sw.append(cb, knob, lab);
      const rm = el('button', 'rm', 'Remove');
      rm.type = 'button';
      rm.setAttribute('aria-label', 'Remove ' + w.name);
      rm.onclick = () => save(rm, (l) => l.filter((x) => x.place_id !== w.place_id), 'Removed ' + w.name + '.');
      head.append(ic, who, sw, rm);
      const chips = el('div', 'gwk');
      chips.setAttribute('role', 'group');
      chips.setAttribute('aria-label', 'Keywords for ' + w.name);
      for (const kw of w.keywords) {
        const c = el('button', 'chip kw', kw);
        c.type = 'button';
        c.title = 'Remove keyword';
        c.setAttribute('aria-label', 'Remove keyword ' + kw);
        c.dataset.k = 'kw' + w.place_id; // after a removal focus lands on this game's first chip
        c.onclick = () => save(c, (l) => { const x = at(l, w.place_id); x.keywords = x.keywords.filter((y) => y !== kw); return l; });
        chips.append(c);
      }
      const f = el('form', 'gwadd'), inp = el('input'), add = mkBtn('+ Keyword');
      f.autocomplete = 'off';
      inp.type = 'text';
      inp.maxLength = 40;
      inp.placeholder = 'Add keyword (e.g. Mythic)';
      inp.setAttribute('aria-label', 'New keyword for ' + w.name);
      inp.dataset.k = 'in' + w.place_id;
      add.type = 'submit';
      f.append(inp, add);
      f.onsubmit = async (e) => {
        e.preventDefault();
        const kw = inp.value.trim();
        if (!kw) return inp.focus();
        if (w.keywords.some((x) => x.toLowerCase() === kw.toLowerCase())) return toast('That keyword is already there.', 'error');
        if (await save(add, (l) => (at(l, w.place_id).keywords.push(kw), l))) $('gwList').querySelector(`[data-k="in${w.place_id}"]`)?.focus();
      };
      card.append(head, chips, f);
      return card;
    }));
    $('gwAddBtn').disabled = ws.length >= 20;
    loadInfo();
    renderClients();
  }

  $('gwAdd').onsubmit = async (e) => {
    e.preventDefault();
    const id = placeIdOf($('gwPlace').value);
    if (!id) return toast('Enter a place ID or a roblox.com/games link.', 'error');
    if (watches().some((w) => String(w.place_id) === id)) return toast('That game is already watched.', 'error');
    let g = info.get(id);
    if (!g) { try { g = (await invoke('game_info', { places: [id] }))[0]; } catch {} }
    if (g) info.set(id, g);
    const name = (g && g.name) || 'Place ' + id;
    const w = { place_id: Number(id), name, keywords: ['Mythic', 'Secret', 'Legendary'], enabled: true };
    if (await save($('gwAddBtn'), (l) => [...l, w], 'Watching ' + name + '.')) $('gwPlace').value = '';
  };

  // ---- accounts + test scan ----
  let clients = [], sig = '';
  async function loadClients() {
    if ($('app').hidden || $('pgGames').hidden) return;
    try { clients = await invoke('drop_clients'); } catch { return; }
    const s = JSON.stringify(clients);
    if (s !== sig) { sig = s; renderClients(); } // re-render only on change so keyboard focus stays put
  }
  function renderClients() {
    const ids = new Set(watches().filter((w) => w.enabled).map((w) => w.place_id));
    $('gcEmpty').hidden = clients.length > 0;
    keep($('gcList'), clients.map((c) => {
      const row = el('div', 'gc'), top = el('div', 'gch'), who = el('div', 'who');
      const watched = c.place_id != null && ids.has(c.place_id);
      const [cls, txt] = !watched ? ['dim', c.place_id == null ? 'Place unknown (launch it from this app)' : 'Not in a watched game']
        : c.minimized ? ['warn', 'Minimized — can’t scan'] : ['ok', 'Scanning ' + gameName(c.place_id)];
      who.append(el('b', '', c.name), el('span', 'gst ' + cls, txt));
      const b = mkBtn('Test scan');
      b.type = 'button';
      b.title = 'Read the text on this window now';
      b.dataset.k = 'scan' + c.user_id;
      b.onclick = async () => {
        if (b.getAttribute('aria-busy')) return;
        b.setAttribute('aria-busy', 'true'); // not disabled: that would drop keyboard focus
        b.firstChild.textContent = 'Scanning…';
        try { scanOut.set(c.user_id, { ok: true, t: (await invoke('test_drop_scan', { userId: c.user_id })) || '(no text found)' }); }
        catch (e) { scanOut.set(c.user_id, { ok: false, t: String(e) }); }
        renderClients();
      };
      top.append(who, b);
      row.append(top);
      const out = scanOut.get(c.user_id);
      if (out) {
        const pre = el('pre', 'gocr' + (out.ok ? '' : ' bad'), out.t);
        pre.tabIndex = 0;
        pre.setAttribute('aria-label', 'Text read from ' + c.name);
        row.append(pre);
      }
      return row;
    }));
  }

  // ---- live feed ----
  async function loadFeed() {
    try { feed = await invoke('drop_feed', { limit: 50 }); } catch { return; }
    renderFeed();
  }
  function renderFeed() {
    $('gdEmpty').hidden = feed.length > 0;
    $('gdList').replaceChildren(...feed.map((d) => {
      const row = el('div', 'hrow'), who = el('div', 'who'), k = el('span', 'hk ok', d.keyword), w = el('time', '', fmtWhen(d.ts));
      who.append(el('b', '', d.name + ' · ' + gameName(d.place_id)), el('span', '', d.text));
      w.dateTime = new Date(d.ts * 1000).toISOString();
      row.append(who, k, w);
      return row;
    }));
  }

  let ctx = null;
  function beep() {
    try {
      ctx = ctx || new AudioContext();
      [880, 1320].forEach((f, i) => {
        const o = ctx.createOscillator(), g = ctx.createGain(), t = ctx.currentTime + i * 0.12;
        o.frequency.value = f;
        g.gain.setValueAtTime(0.12, t);
        g.gain.exponentialRampToValueAtTime(0.001, t + 0.18);
        o.connect(g).connect(ctx.destination);
        o.start(t);
        o.stop(t + 0.2);
      });
    } catch {}
  }

  window.__TAURI__.event.listen('drop', (e) => {
    const d = e.payload;
    feed = [d, ...feed].slice(0, 100);
    renderFeed();
    beep();
    toast(`${d.keyword}! ${d.name} in ${gameName(d.place_id)}`, 'ok', { label: 'View', fn: () => showPage('games') });
  });
})();

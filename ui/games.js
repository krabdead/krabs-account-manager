'use strict';
// Games page, part 1: shared window.Drops API, watched games, checklist, rarity tiers, open accounts + test scan.
// Uses app.js globals (toast, showPage, applySettings, placeIdOf, withImg).
(() => {
  const invoke = window.__TAURI__.core.invoke;
  const $ = (id) => document.getElementById(id);
  const el = (tag, cls, txt) => { const n = document.createElement(tag); if (cls) n.className = cls; if (txt != null) n.textContent = txt; return n; };
  const mkBtn = (txt) => { const b = el('button', 'btn'); b.type = 'button'; b.append(el('span', 'lbl', txt)); return b; };
  const SOUNDS = ['chime', 'bell', 'fanfare', 'ping', 'none'];
  const info = new Map(); // place id (string) -> {name, icon}
  const subs = [];
  let saveQ = Promise.resolve();
  let scanOut = new Map(), scanning = new Set(), clients = [], sig = '', poll = 0, shown = false, loading = null, epoch = 0;

  // ---- shared API ----
  const fire = (r) => subs.forEach((f) => { try { f(r); } catch (e) { console.error(e); } });
  const watches = () => (D.cfg ? D.cfg.watches : []);
  const D = window.Drops = {
    cfg: null, sel: null, play: null,
    tier: (n) => (D.cfg && D.cfg.tiers.find((t) => t.name === n)) || null,
    color: (n) => (D.tier(n) || {}).color || '#a78bfa',
    gameName: (id) => { const w = watches().find((x) => x.place_id === id); return w ? w.name : (info.get(String(id)) || {}).name || 'Place ' + id; },
    on: (fn) => { subs.push(fn); },
    visible: () => shown,
    // saves run one after another, each on the config the previous one returned, so quick edits don't undo each other
    save: (edit) => (saveQ = saveQ.then(async () => {
      if (!D.cfg) await ensure(); // never write a config we did not just load (after reset or a failed first load)
      if (!D.cfg) return null;
      const ep = epoch;
      try {
        const c = JSON.parse(JSON.stringify(D.cfg)), n = await invoke('save_drop_config', { config: edit(c) || c });
        if (ep === epoch) setCfg(n);
        return D.cfg;
      } catch (e) { toast(String(e), 'error'); return null; }
    })),
    // forget everything (lock / reset all): config, feed, stats, gallery, webhook flag and caches clear via the 'reset' event
    reset: () => {
      epoch++; D.cfg = null; D.sel = null; info.clear(); scanOut.clear(); scanning.clear(); clients = []; sig = ''; loading = null;
      [wList, cList, tList, aList].forEach((b) => b.replaceChildren());
      fire('reset');
    },
    reload: async () => {
      const ep = epoch;
      try { const c = await invoke('get_drop_config'); if (ep === epoch) setCfg(c); } catch (e) { toast(String(e), 'error'); }
    },
  };
  function setCfg(c) {
    D.cfg = c;
    const old = D.sel;
    if (!watches().some((w) => w.place_id === D.sel)) D.sel = watches().length ? watches()[0].place_id : null;
    fire('cfg');
    if (old !== D.sel) fire('sel');
  }
  const ensure = () => D.cfg || loading || (loading = D.reload().finally(() => { loading = null; }));

  // ---- page switching: wrap app.js showPage so every nav hides/shows this page too ----
  const baseShow = showPage;
  showPage = (p) => {
    baseShow(p === 'games' ? 'none' : p);
    const on = p === 'games';
    $('pgGames').hidden = !on;
    $('navGames').classList.toggle('active', on);
    on ? $('navGames').setAttribute('aria-current', 'page') : $('navGames').removeAttribute('aria-current');
    clearInterval(poll);
    if (on) { ensure(); loadClients(); poll = setInterval(loadClients, 3000); }
    if (on !== shown) { shown = on; fire(on ? 'show' : 'hide'); }
  };
  $('navGames').onclick = () => showPage('games');
  const baseApply = applySettings;
  applySettings = () => { baseApply(); ensure(); }; // runs once the vault is unlocked

  // rebuild a list, then put keyboard focus back on the control with the same data-k
  const keep = (box, nodes) => {
    const k = box.contains(document.activeElement) ? document.activeElement.dataset.k : null;
    box.replaceChildren(...nodes);
    if (k) box.querySelector(`[data-k="${CSS.escape(k)}"]`)?.focus();
  };
  const icon = (d) => { const i = el('i', 'si'); i.setAttribute('aria-hidden', 'true'); i.innerHTML = '<svg viewBox="0 0 24 24"><path d="' + d + '"/></svg>'; return i; }; // d is a constant below
  const card = (id, path, title, sub) => {
    const c = $(id), h = el('div', 'sch'), t = el('div'), p = el('p', 'muted', sub);
    t.append(el('h3', '', title), p);
    h.append(icon(path), t);
    c.replaceChildren(h);
    return { c, p };
  };
  const field = (inp, label, k) => { inp.setAttribute('aria-label', label); if (k) inp.dataset.k = k; return inp; };
  const sel = () => watches().find((w) => w.place_id === D.sel) || null;

  async function loadInfo() {
    const need = watches().map((w) => String(w.place_id)).filter((p) => !info.has(p));
    if (!need.length) return;
    need.forEach((p) => info.set(p, null));
    try { for (const g of await invoke('game_info', { places: need })) info.set(String(g.place_id), g); } catch { need.forEach((p) => info.delete(p)); return; }
    renderWatch();
  }

  // ---- watched games ----
  const W = card('gcWatch', 'M12 3.5l2.6 5.3 5.9.9-4.3 4.1 1 5.8L12 16.9l-5.2 2.7 1-5.8L3.5 9.7l5.9-.9z', 'Watched games', 'Pick a game to edit its checklist. Up to 20.');
  const wList = el('div', 'gl'), wEmpty = el('p', 'muted gempty', 'No games yet — add a place ID or roblox.com/games link.');
  const wForm = el('form', 'gwadd'), wIn = field(el('input'), 'Place ID or game link'), wBtn = mkBtn('Add game');
  wForm.autocomplete = 'off';
  wIn.type = 'text';
  wIn.placeholder = 'Place ID or roblox.com/games link';
  wBtn.type = 'submit';
  wForm.append(wIn, wBtn);
  W.c.append(wList, wEmpty, wForm);

  function renderWatch() {
    const ws = watches();
    wEmpty.hidden = ws.length > 0;
    wBtn.disabled = ws.length >= 20;
    keep(wList, ws.map((w) => {
      const row = el('div', 'gw' + (w.place_id === D.sel ? ' on' : '')), ic = el('i', 'gico lg'), pick = el('button', 'who gpick'), g = info.get(String(w.place_id));
      if (g) withImg(ic, g.icon);
      pick.type = 'button';
      pick.dataset.k = 'pick' + w.place_id;
      pick.setAttribute('aria-pressed', String(w.place_id === D.sel));
      pick.append(el('b', '', w.name || 'Place ' + w.place_id), el('span', '', String(w.place_id)));
      pick.onclick = () => { if (D.sel !== w.place_id) { D.sel = w.place_id; renderAll(); fire('sel'); } };
      const sw = el('label', 'sw'), cb = el('input'), lab = el('span', 'vh', 'Watch ' + w.name);
      cb.type = 'checkbox';
      cb.checked = w.enabled;
      cb.dataset.k = 'on' + w.place_id;
      cb.onchange = async () => { if (!(await D.save((c) => { c.watches.find((x) => x.place_id === w.place_id).enabled = cb.checked; }))) cb.checked = !cb.checked; };
      sw.append(cb, el('i', 'knob'), lab);
      const rm = el('button', 'rm', 'Remove');
      rm.type = 'button';
      rm.setAttribute('aria-label', 'Remove ' + w.name);
      rm.onclick = () => D.save((c) => { c.watches = c.watches.filter((x) => x.place_id !== w.place_id); });
      row.append(ic, pick, sw, rm);
      return row;
    }));
    loadInfo();
  }

  wForm.onsubmit = async (e) => {
    e.preventDefault();
    const id = placeIdOf(wIn.value);
    if (!id || !Number.isSafeInteger(Number(id))) return toast('Enter a place ID or a roblox.com/games link.', 'error');
    if (!D.cfg) await ensure(); // first load failed: retry now
    if (!D.cfg) return toast('Could not load the game settings. Try again.', 'error');
    if (watches().some((w) => String(w.place_id) === id)) return toast('That game is already watched.', 'error');
    if (watches().length >= 20) return toast('Up to 20 games.', 'error');
    let g = info.get(id);
    if (!g) { try { g = (await invoke('game_info', { places: [id] }))[0]; } catch {} }
    if (g) info.set(id, g);
    const name = (g && g.name) || 'Place ' + id;
    const ok = await D.save((c) => { c.watches.push({ place_id: Number(id), name, enabled: true, items: c.tiers.map((t) => ({ text: t.name.replace(/\s*\(.*\)\s*$/, '') || t.name, tier: t.name, enabled: true })) }); }); // tier "Limited (exclusive)" is looked for as "Limited"
    if (ok) { wIn.value = ''; D.sel = Number(id); renderAll(); fire('sel'); toast('Watching ' + name + '.', 'ok'); }
  };

  // ---- detection checklist ----
  const C = card('gcCheck', 'M5 12l4 4 10-10', 'Detection checklist', 'Only checked items are detected. Pick a tier to colour and sound the alert.');
  const cName = el('p', 'muted'), cList = el('div', 'gl'), cEmpty = el('p', 'muted gempty', 'No items yet.');
  const cForm = el('form', 'gwadd'), cIn = field(el('input'), 'New item text'), cTier = field(el('select'), 'Tier for new item'), cBtn = mkBtn('Add');
  cForm.autocomplete = 'off';
  cIn.type = 'text';
  cIn.maxLength = 40; // backend limit
  cIn.placeholder = 'Text to look for (e.g. Mythic)';
  cBtn.type = 'submit';
  cForm.append(cIn, cTier, cBtn);
  // ignore phrases: OCR lines with any of these never alert (reward popups that mention a rarity)
  const iHead = el('p', 'muted gihead', 'Ignore lines with'), iList = el('div', 'gwk'), iForm = el('form', 'gwadd'), iIn = field(el('input'), 'New ignore phrase'), iBtn = mkBtn('Add');
  iList.setAttribute('role', 'group');
  iList.setAttribute('aria-label', 'Ignore lines with');
  iForm.autocomplete = 'off';
  iIn.type = 'text';
  iIn.maxLength = 60; // backend limit
  iIn.placeholder = 'Phrase (e.g. already have)';
  iBtn.type = 'submit';
  iForm.append(iIn, iBtn);
  const lsw = el('label', 'sw'), lcb = el('input');
  lcb.type = 'checkbox';
  lsw.append(lcb, el('i', 'knob'), el('span', '', 'Only when an item starts a line (drop cards like "MYTHIC - RAID BOSS")'));
  lcb.onchange = async () => { const on = lcb.checked; if (!(await D.save((c) => { c.watches.find((x) => x.place_id === D.sel).line_start = on; }))) lcb.checked = !on; };
  C.c.append(cName, cList, cEmpty, cForm, lsw, iHead, iList, iForm);

  function fillTiers(s, v) {
    const none = el('option', '', 'No tier');
    none.value = '';
    s.replaceChildren(none, ...D.cfg.tiers.map((t) => { const o = el('option', '', t.name); o.value = t.name; return o; }));
    s.value = D.cfg.tiers.some((t) => t.name === v) ? v : '';
  }
  const dot = (tier) => { const d = el('i', 'gdot'); d.style.background = D.color(tier); d.setAttribute('aria-hidden', 'true'); return d; };
  const items = (c) => c.watches.find((x) => x.place_id === D.sel).items;

  const ignores = (c) => c.watches.find((x) => x.place_id === D.sel).ignore;
  function renderIgnore(w) {
    iHead.hidden = iForm.hidden = !w;
    keep(iList, w ? (w.ignore || []).map((p) => {
      const c = el('button', 'chip kw', p);
      c.type = 'button';
      c.title = 'Remove phrase';
      c.dataset.k = 'ign'; // after a removal focus lands on the first chip
      c.setAttribute('aria-label', 'Remove ignore phrase ' + p);
      c.onclick = () => D.save((cfg) => { const l = ignores(cfg); l.splice(l.indexOf(p), 1); });
      return c;
    }) : []);
  }
  iForm.onsubmit = async (e) => {
    e.preventDefault();
    const p = iIn.value.trim();
    if (!p) return iIn.focus();
    const w = sel();
    if (!w) return;
    if ((w.ignore || []).some((x) => x.toLowerCase() === p.toLowerCase())) return toast('That phrase is already there.', 'error');
    if (await D.save((c) => { const x = c.watches.find((y) => y.place_id === D.sel); x.ignore = [...(x.ignore || []), p]; })) { iIn.value = ''; iIn.focus(); }
  };

  function renderCheck() {
    const w = sel();
    cName.textContent = w ? 'Game: ' + w.name : 'Add a game first.';
    cEmpty.hidden = !w || w.items.length > 0;
    cForm.hidden = !w;
    renderIgnore(w);
    lsw.hidden = !w;
    lcb.checked = !!(w && w.line_start);
    if (!w) return keep(cList, []);
    fillTiers(cTier, cTier.value);
    keep(cList, w.items.map((it, i) => {
      const row = el('div', 'gi'), cb = el('input'), txt = el('span', 'gtx', it.text), s = field(el('select'), 'Tier for ' + it.text, 'tier' + i), rm = el('button', 'rm', 'Remove');
      cb.type = 'checkbox';
      cb.checked = it.enabled;
      field(cb, 'Detect ' + it.text, 'cb' + i);
      cb.onchange = async () => { if (!(await D.save((c) => { items(c)[i].enabled = cb.checked; }))) cb.checked = !cb.checked; };
      fillTiers(s, it.tier);
      s.onchange = () => D.save((c) => { items(c)[i].tier = s.value; });
      rm.type = 'button';
      rm.dataset.k = 'rm' + i;
      rm.setAttribute('aria-label', 'Remove ' + it.text);
      rm.onclick = () => D.save((c) => { items(c).splice(i, 1); });
      row.append(cb, txt, dot(it.tier), s, rm);
      return row;
    }));
  }
  cForm.onsubmit = async (e) => {
    e.preventDefault();
    const t = cIn.value.trim();
    if (!t) return cIn.focus();
    if (items({ watches: watches() }).some((x) => x.text.toLowerCase() === t.toLowerCase())) return toast('That item is already there.', 'error');
    if (await D.save((c) => { items(c).push({ text: t, tier: cTier.value, enabled: true }); })) { cIn.value = ''; cIn.focus(); }
  };

  // ---- rarity tiers ----
  const T = card('gcTiers', 'M12 3l8 4.5v9L12 21l-8-4.5v-9z', 'Rarity tiers', 'Colour and alert sound for each rarity.');
  const tList = el('div', 'gl'), tForm = el('form', 'gwadd'), tIn = field(el('input'), 'New tier name'), tBtn = mkBtn('Add tier');
  tForm.autocomplete = 'off';
  tIn.type = 'text';
  tIn.maxLength = 20; // backend limit
  tIn.placeholder = 'New tier (e.g. Mythic)';
  tBtn.type = 'submit';
  tForm.append(tIn, tBtn);
  T.c.append(tList, tForm);
  const tierAt = (c, name) => c.tiers.find((t) => t.name === name);

  function renderTiers() {
    keep(tList, D.cfg.tiers.map((t, i) => {
      const row = el('div', 'gi'), col = field(el('input'), 'Colour of ' + t.name, 'tc' + i), nm = field(el('input', 'gtn'), 'Name of ' + t.name, 'tn' + i);
      const snd = field(el('select'), 'Sound for ' + t.name, 'ts' + i), pv = el('button', 'btn', '\u25B6'), rm = el('button', 'rm', 'Remove');
      col.type = 'color';
      col.value = t.color;
      col.onchange = () => D.save((c) => { tierAt(c, t.name).color = col.value; });
      nm.type = 'text';
      nm.maxLength = 20;
      nm.value = t.name;
      nm.onchange = () => {
        const v = nm.value.trim();
        if (!v || D.cfg.tiers.some((x) => x !== t && x.name.toLowerCase() === v.toLowerCase())) { nm.value = t.name; return toast('Tier needs a unique name.', 'error'); }
        D.save((c) => { tierAt(c, t.name).name = v; c.watches.forEach((w) => w.items.forEach((it) => { if (it.tier === t.name) it.tier = v; })); });
      };
      for (const s of SOUNDS) { const o = el('option', '', s); o.value = s; snd.append(o); }
      snd.value = t.sound;
      snd.onchange = () => D.save((c) => { tierAt(c, t.name).sound = snd.value; });
      pv.type = 'button';
      pv.setAttribute('aria-label', 'Preview sound for ' + t.name);
      pv.onclick = () => D.play?.(snd.value);
      rm.type = 'button';
      rm.dataset.k = 'tr' + i;
      rm.setAttribute('aria-label', 'Remove tier ' + t.name);
      rm.onclick = () => D.save((c) => { c.tiers = c.tiers.filter((x) => x.name !== t.name); c.watches.forEach((w) => w.items.forEach((it) => { if (it.tier === t.name) it.tier = ''; })); });
      row.append(col, nm, snd, pv, rm);
      return row;
    }));
  }
  tForm.onsubmit = async (e) => {
    e.preventDefault();
    const v = tIn.value.trim();
    if (!v) return tIn.focus();
    if (D.cfg.tiers.some((x) => x.name.toLowerCase() === v.toLowerCase())) return toast('That tier already exists.', 'error');
    if (await D.save((c) => { c.tiers.push({ name: v, color: '#a78bfa', sound: 'chime' }); })) { tIn.value = ''; tIn.focus(); }
  };

  // ---- open accounts + test scan ----
  const A = card('gcAcc', 'M4 5h16v11H4zM8 20h8', 'Open accounts', 'Windows that can be scanned for drops.');
  const aList = el('div', 'gl'), aEmpty = el('p', 'muted gempty', 'No open Roblox windows.');
  A.c.append(aList, aEmpty);

  async function loadClients() {
    if ($('app').hidden || $('pgGames').hidden) return;
    try { clients = await invoke('drop_clients'); } catch { return; }
    const s = JSON.stringify(clients);
    if (s !== sig) { sig = s; renderClients(); } // re-render only on change so keyboard focus stays put
  }
  function renderClients() {
    const ids = new Set(watches().filter((w) => w.enabled).map((w) => w.place_id));
    aEmpty.hidden = clients.length > 0;
    keep(aList, clients.map((c) => {
      const row = el('div', 'gcl'), top = el('div', 'gch'), who = el('div', 'who');
      const watched = c.place_id != null && ids.has(c.place_id);
      const [cls, txt] = !watched ? ['dim', c.place_id == null ? 'Place unknown' : 'Not in a watched game']
        : c.status || c.minimized ? ['warn', c.status || 'Minimized \u2014 can\u2019t scan'] : ['ok', 'Scanning ' + D.gameName(c.place_id)];
      who.append(el('b', '', c.name), el('span', 'gst ' + cls, txt));
      const b = mkBtn('Test scan');
      b.title = 'Read the text on this window now';
      b.dataset.k = 'scan' + c.user_id;
      if (scanning.has(c.user_id)) { b.setAttribute('aria-busy', 'true'); b.firstChild.textContent = 'Scanning\u2026'; }
      b.onclick = async () => {
        if (scanning.has(c.user_id)) return;
        scanning.add(c.user_id);
        b.setAttribute('aria-busy', 'true'); // not disabled: that would drop keyboard focus
        b.firstChild.textContent = 'Scanning\u2026';
        if (window.GamesLive) await GamesLive.ready(c.user_id); // minimized windows can't be captured: dock it first
        try { scanOut.set(c.user_id, { ok: true, t: (await invoke('test_drop_scan', { userId: c.user_id })) || '(no text found)' }); }
        catch (e) { scanOut.set(c.user_id, { ok: false, t: String(e) }); }
        scanning.delete(c.user_id);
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

  function renderAll() { renderWatch(); renderCheck(); renderTiers(); renderClients(); }
  D.on((r) => { if (D.cfg && (r === 'cfg')) renderAll(); });
})();

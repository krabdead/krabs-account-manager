'use strict';
const { invoke } = window.__TAURI__.core;
const $ = (id) => document.getElementById(id);
let accounts = [];
let needsSetup = false;
let busy = false;
const selected = new Set();

// ---- helpers ----
function toast(msg, kind = 'info', act) {
  const t = document.createElement('div');
  t.className = 'toast ' + kind;
  const p = document.createElement('p');
  p.textContent = msg;
  const x = document.createElement('button');
  x.textContent = '×';
  x.setAttribute('aria-label', 'Dismiss');
  const close = () => { t.classList.add('out'); setTimeout(() => t.remove(), 300); };
  x.onclick = close;
  t.append(p);
  if (act) {
    const a = document.createElement('button');
    a.className = 'act';
    a.textContent = act.label;
    a.onclick = () => { close(); act.fn(); };
    t.append(a);
  }
  t.append(x);
  $('toasts').append(t);
  if (kind !== 'error') setTimeout(close, 5000);
}
const setStatus = (s) => { $('status').textContent = s; $('status').classList.toggle('on', s !== 'Ready'); };

// Run an async call: lock the UI, show spinner on `btn`.
async function run(btn, status, fn) {
  if (busy) return;
  busy = true;
  document.querySelectorAll('#app button,#app input,#lockForm button,#lockForm input').forEach((e) => { if (!e.disabled) { e.disabled = true; e.dataset.was = '1'; } });
  const f = document.activeElement;
  btn?.classList.add('busy');
  setStatus(status);
  try { return await fn(); }
  catch (e) { toast(String(e), 'error'); }
  finally {
    busy = false;
    document.querySelectorAll('[data-was]').forEach((e) => { e.disabled = false; delete e.dataset.was; });
    btn?.classList.remove('busy');
    if (f?.isConnected && document.activeElement === document.body) f.focus(); // disabling dropped keyboard focus
    setStatus('Ready');
  }
}

// ripple on any .btn click
document.addEventListener('pointerdown', (e) => {
  const b = e.target.closest('.btn');
  if (!b || b.disabled) return;
  const r = b.getBoundingClientRect(), s = Math.max(r.width, r.height) * 2;
  const d = document.createElement('i');
  d.className = 'ripple';
  d.style.cssText = `width:${s}px;height:${s}px;left:${e.clientX - r.left - s / 2}px;top:${e.clientY - r.top - s / 2}px`;
  b.append(d);
  setTimeout(() => d.remove(), 650);
});

// ---- lock screen ----
function showLock() {
  $('app').hidden = true;
  $('lock').hidden = false;
  showPage('acc');
  selected.clear();
  $('lockTitle').textContent = needsSetup ? 'Create a master password' : 'Unlock';
  $('lockHint').hidden = $('pw2').hidden = !needsSetup;
  $('lockBtn').firstElementChild.textContent = needsSetup ? 'Create password' : 'Unlock';
  $('pw').autocomplete = needsSetup ? 'new-password' : 'current-password';
  $('pw').value = $('pw2').value = '';
  $('pw').focus();
  $('forgotBtn').hidden = needsSetup;
  $('resetBox').hidden = $('resetBtn').disabled = true;
  $('delTxt').value = '';
}

function lockError(msg) {
  $('lockErr').textContent = msg;
  const c = $('lockForm');
  c.classList.remove('shake');
  void c.offsetWidth; // restart animation
  c.classList.add('shake');
  $('pw').value = $('pw2').value = '';
  $('pw').focus();
}

$('lockForm').addEventListener('submit', async (e) => {
  e.preventDefault();
  const pw = $('pw').value;
  $('lockErr').textContent = '';
  if (needsSetup) {
    if (pw.length < 8) return lockError('Password must be at least 8 characters.');
    if (pw !== $('pw2').value) return lockError('Passwords do not match.');
  } else if (!pw) return;
  let failed = false;
  const res = await run($('lockBtn'), needsSetup ? 'Creating…' : 'Unlocking…', async () => {
    try {
      if (needsSetup) { const a = await invoke('create_password', { password: pw }); needsSetup = false; return { accounts: a }; }
      return await invoke('unlock', { password: pw });
    } catch (err) { failed = true; lockError(String(err)); }
  });
  if (failed) return $('pw').focus();
  if (!res) return;
  accounts = res.accounts || [];
  $('lock').hidden = true;
  $('app').hidden = false;
  render();
  loadAvatars();
  loadSettings();
  refreshStatus();
  if (res.warning) toast(res.warning, 'error');
});

// ---- accounts ----
function initials(a) {
  const w = (a.display_name || a.name || '?').trim().split(/\s+/);
  return ((w.length > 1 ? w[0][0] + w[1][0] : w[0].slice(0, 2)) || '?').toUpperCase();
}

// ---- thumbnails: URLs come only from the backend (https://*.rbxcdn.com); on a load error the initials/placeholder stay ----
const avCache = new Map(), gameCache = new Map(), gameTried = new Set();
function withImg(host, url, cls) {
  if (!url) return;
  const im = new Image();
  im.alt = '';
  if (cls) im.className = cls;
  im.onload = () => host.replaceChildren(im);
  im.src = url;
}
const placeIdOf = (s) => { const m = /^\s*(\d{1,19})\s*$/.exec(s) || /\/games\/(\d+)/.exec(s) || /[?&]placeId=(\d+)/i.exec(s); return m ? m[1] : ''; };
async function loadAvatars() {
  if (!accounts.length) return;
  try {
    for (const [id, url] of await invoke('avatars', { userIds: accounts.map((a) => a.user_id) })) avCache.set(id, url);
  } catch { return; }
  document.querySelectorAll('[data-av]').forEach((el) => withImg(el, avCache.get(Number(el.dataset.av))));
}
// fetch name+icon for places not tried yet, then repaint everything that shows them
async function loadGames(places) {
  const need = places.filter((p) => placeIdOf(p) && !gameTried.has(placeIdOf(p)));
  if (!need.length || $('app').hidden) return;
  need.forEach((p) => gameTried.add(placeIdOf(p)));
  try { for (const g of await invoke('game_info', { places: need })) gameCache.set(String(g.place_id), g); } catch { need.forEach((p) => gameTried.delete(placeIdOf(p))); return; }
  renderGames();
  paintPrev();
  paintSrvHead();
}
const gameOf = (s) => gameCache.get(placeIdOf(s));

const PALETTE = [['#a78bfa', 'Violet'], ['#f472b6', 'Pink'], ['#fb7185', 'Red'], ['#fb923c', 'Orange'], ['#fbbf24', 'Amber'], ['#4ade80', 'Green'], ['#22d3ee', 'Cyan'], ['#60a5fa', 'Blue']];
const ICO = {
  pencil: 'M4 20h4L19 9l-4-4L4 16zM13.5 6.5l4 4',
  warn: 'M12 4l9 16H3zM12 10v4M12 17h.01',
  loop: 'M17 2l3 3-3 3M4 11V9a4 4 0 0 1 4-4h12M7 22l-3-3 3-3M20 13v2a4 4 0 0 1-4 4H4',
};
function icon(d) {
  const s = document.createElementNS(NS, 'svg'), p = document.createElementNS(NS, 'path');
  s.setAttribute('viewBox', '0 0 24 24');
  s.setAttribute('aria-hidden', 'true');
  p.setAttribute('d', d);
  s.append(p);
  return s;
}
const statusMap = new Map(), stEls = new Map();
let groupFilter = '';
const knownGroups = () => [...new Set([...(settings.groups || []), ...accounts.map((a) => a.group).filter(Boolean)])];
const shown = () => { const l = accounts.filter((a) => !groupFilter || a.group === groupFilter); return window.Acc2 ? Acc2.apply(l) : l; };

const PRES = { offline: ['', 'Offline'], online: ['on', 'Online'], ingame: ['game', 'In game'], instudio: ['studio', 'In Studio'], unknown: ['', 'Status unknown'] };
function paintStatus(a) {
  const el = stEls.get(a.user_id), s = statusMap.get(a.user_id);
  if (!el) return;
  el.replaceChildren();
  el.hidden = !s;
  if (!s) return;
  if (s.cookie_ok === false) {
    const b = document.createElement('span');
    b.className = 'badge';
    b.append(icon(ICO.warn), 'Login expired');
    el.append(b);
    return;
  }
  const [c, t] = PRES[s.presence] || PRES.unknown;
  const dot = document.createElement('i'), tx = document.createElement('em');
  dot.className = 'dot ' + c;
  tx.className = 'txt';
  tx.textContent = s.presence === 'ingame' && s.last_location ? `${t}: ${s.last_location}` : t;
  tx.title = tx.textContent;
  el.append(dot, tx);
  if (s.robux != null) {
    const r = document.createElement('em');
    r.className = 'rb';
    r.textContent = 'R$ ' + Number(s.robux).toLocaleString();
    r.title = 'Robux';
    el.append(r);
  }
}

function renderGbar() {
  const g = knownGroups(), bar = $('gbar');
  if (groupFilter && !g.includes(groupFilter)) groupFilter = '';
  bar.hidden = !g.length;
  const chip = (label, val) => {
    const c = document.createElement('button');
    c.type = 'button';
    c.className = 'chip';
    c.textContent = label;
    c.title = label;
    c.setAttribute('aria-pressed', String(groupFilter === val));
    c.onclick = () => { groupFilter = val; render(); };
    return c;
  };
  const kids = [chip('All', ''), ...g.map((x) => chip(x, x))];
  if (groupFilter) {
    const b = document.createElement('button');
    b.type = 'button';
    b.className = 'btn';
    b.textContent = 'Select group';
    b.title = 'Select every account in ' + groupFilter;
    b.onclick = () => document.querySelectorAll('#list .check input').forEach((cb) => { if (!cb.checked) cb.click(); });
    kids.push(b);
  }
  bar.replaceChildren(...kids);
}

function render() {
  const list = $('list');
  closeEdit(false);
  list.replaceChildren();
  stEls.clear();
  for (const id of [...selected]) if (!accounts.some((a) => a.user_id === id)) selected.delete(id);
  renderGbar();
  $('empty').hidden = shown().length > 0;
  $('empty').textContent = accounts.length ? 'No accounts in this group yet — use the pencil on an account to add it.' : 'No accounts yet — click Add account.';
  shown().forEach((a, i) => {
    const row = document.createElement('div');
    row.className = 'acc' + (selected.has(a.user_id) ? ' sel' : '');
    row.style.setProperty('--i', Math.min(i, 12));
    if (a.color) row.style.setProperty('--c', a.color);
    if (a.note) row.title = a.note;

    const lab = document.createElement('label');
    lab.className = 'check';
    const cb = document.createElement('input');
    cb.type = 'checkbox';
    cb.checked = selected.has(a.user_id);
    cb.setAttribute('aria-label', 'Select ' + (a.display_name || a.name));
    const box = document.createElement('i');
    box.className = 'box';
    lab.append(cb, box);
    lab.onclick = (e) => e.stopPropagation();
    cb.onchange = () => { cb.checked ? selected.add(a.user_id) : selected.delete(a.user_id); row.classList.toggle('sel', cb.checked); syncAll(); };

    const av = document.createElement('div');
    av.className = 'av';
    av.textContent = initials(a);
    av.setAttribute('aria-hidden', 'true');
    av.style.setProperty('--h', 250 + (Number(a.user_id) * 37) % 70); // stable per-account violet/magenta hue
    av.dataset.av = a.user_id;
    withImg(av, avCache.get(a.user_id));

    const who = document.createElement('div');
    who.className = 'who';
    const dn = document.createElement('b');
    dn.textContent = a.display_name || a.name;
    const sub = document.createElement('div');
    sub.className = 'sub';
    const un = document.createElement('span');
    un.textContent = '@' + a.name;
    sub.append(un);
    if (a.group) {
      const gc = document.createElement('i');
      gc.className = 'gc';
      gc.textContent = a.group;
      gc.title = 'Group: ' + a.group;
      sub.append(gc);
    }
    const st = document.createElement('div');
    st.className = 'st';
    stEls.set(a.user_id, st);
    who.append(dn, sub, st);
    if (a.note) {
      const nt = document.createElement('div');
      nt.className = 'nt';
      nt.textContent = a.note;
      who.append(nt);
    }

    const ed = document.createElement('button');
    ed.className = 'ed';
    ed.type = 'button';
    ed.dataset.ed = a.user_id;
    ed.title = 'Edit group, note and colour';
    ed.setAttribute('aria-label', 'Edit ' + (a.display_name || a.name));
    ed.append(icon(ICO.pencil));
    ed.onclick = (e) => { e.stopPropagation(); openEdit(a, ed); };

    const rm = document.createElement('button');
    rm.className = 'rm';
    rm.textContent = 'Remove';
    rm.setAttribute('aria-label', 'Remove ' + (a.display_name || a.name));
    let timer;
    rm.onclick = async (e) => {
      e.stopPropagation();
      if (!rm.classList.contains('arm')) {
        rm.classList.add('arm');
        rm.textContent = 'Confirm?';
        timer = setTimeout(() => { rm.classList.remove('arm'); rm.textContent = 'Remove'; }, 3000);
        return;
      }
      clearTimeout(timer);
      const r = await run(rm, 'Removing…', () => invoke('remove_account', { userId: a.user_id }));
      if (r) { accounts = r; render(); toast('Removed ' + (a.display_name || a.name), 'ok'); }
    };
    rm.onblur = () => { clearTimeout(timer); rm.classList.remove('arm'); rm.textContent = 'Remove'; };

    const acts = document.createElement('div');
    acts.className = 'acts';
    acts.append(ed, rm);
    row.onclick = () => cb.click();
    row.append(lab, av, who, acts);
    list.append(row);
    paintStatus(a);
  });
  syncAll();
  buildRejoin();
  if (window.Acc2) Acc2.after();
}

function syncAll() {
  const all = $('selAll'), v = shown(), k = v.filter((a) => selected.has(a.user_id)).length;
  all.checked = v.length > 0 && k === v.length;
  all.indeterminate = k > 0 && !all.checked;
  const n = accounts.length;
  $('accMeta').textContent = n ? `${n} account${n > 1 ? 's' : ''} · ${k} selected` : '';
}
$("selAll").onchange = (e) => {
  const on = e.target.checked; // captured: syncAll() rewrites it per row; no render() so the stagger does not replay
  document.querySelectorAll("#list .check input").forEach((cb) => { if (cb.checked !== on) cb.click(); });
};

// ---- account status (presence, Robux, login health): network calls, so 60 s apart at most ----
let statBusy = false, lastStat = 0, statDirty = false;
async function refreshStatus(manual) {
  if (statBusy) { statDirty = true; return; } // re-run once the in-flight call ends (its result may be stale)
  if ($('app').hidden || !accounts.length) return;
  statBusy = true;
  lastStat = Date.now();
  const b = $('statBtn');
  b.disabled = true;
  b.classList.add('busy');
  try {
    const r = await invoke('account_status', { userIds: accounts.map((a) => a.user_id) });
    if ($('app').hidden) return; // locked while in flight: drop the stale result
    statusMap.clear();
    for (const s of r) statusMap.set(s.user_id, s);
    accounts.forEach(paintStatus);
    if (window.Acc2) Acc2.status();
  } catch (e) { if (manual) toast(String(e), 'error'); }
  finally {
    statBusy = false;
    b.classList.remove('busy');
    if (busy) b.dataset.was = '1'; else b.disabled = false; // run() re-enables flagged buttons itself
    if (statDirty) { statDirty = false; refreshStatus(); }
  }
}
$('statBtn').onclick = () => refreshStatus(true);
setInterval(() => { if (!$('app').hidden && !$('pgAcc').hidden && !document.hidden) refreshStatus(); }, 60000);

// ---- edit popover (group, note, colour) ----
let edAcc = null, edBtn = null, edColor = '';
function paintSw() {
  const mk = (val, name) => {
    const b = document.createElement('button');
    b.type = 'button';
    b.className = 'sw1' + (val ? '' : ' none');
    b.style.setProperty('--c', val || 'transparent');
    b.setAttribute('role', 'radio');
    b.setAttribute('aria-label', name);
    b.title = name;
    b.setAttribute('aria-checked', String(edColor.toLowerCase() === val));
    b.onclick = () => { edColor = val; paintSw(); $('edCol').querySelector('[aria-checked=true]')?.focus(); };
    return b;
  };
  $('edCol').replaceChildren(mk('', 'No colour'), ...PALETTE.map(([v, n]) => mk(v, n)));
}
function openEdit(a, btn) {
  edAcc = a; edBtn = btn; edColor = a.color || '';
  $('edTitle').textContent = 'Edit · ' + (a.display_name || a.name);
  $('edGroup').value = a.group || '';
  $('edNote').value = a.note || '';
  $('grpList').replaceChildren(...knownGroups().map((g) => { const o = document.createElement('option'); o.value = g; return o; }));
  paintSw();
  const p = $('edPop');
  p.hidden = false;
  const r = btn.getBoundingClientRect(), w = p.offsetWidth, h = p.offsetHeight;
  p.style.left = Math.max(8, Math.min(r.right - w, innerWidth - w - 8)) + 'px';
  p.style.top = Math.max(8, Math.min(r.bottom + 6, innerHeight - h - 8)) + 'px';
  $('edGroup').focus();
}
function closeEdit(refocus) {
  if ($('edPop').hidden) return;
  $('edPop').hidden = true;
  if (refocus && edBtn?.isConnected) edBtn.focus();
}
$('edCancel').onclick = () => closeEdit(true);
$('edPop').addEventListener('keydown', (e) => {
  if (e.key === 'Escape') { e.stopPropagation(); closeEdit(true); }
  else if (e.key === 'Enter' && e.target.id === 'edGroup') { e.preventDefault(); $('edSave').click(); }
});
document.addEventListener('pointerdown', (e) => { if (!$('edPop').hidden && !e.target.closest('#edPop,.ed')) closeEdit(false); });
$('edSave').onclick = async () => {
  const a = edAcc, group = $('edGroup').value.trim(), note = $('edNote').value.trim();
  const r = await run($('edSave'), 'Saving…', () => invoke('update_account', { userId: a.user_id, group, note, color: edColor }));
  if (!r) return;
  closeEdit(false);
  accounts = r;
  render();
  document.querySelector(`[data-ed="${a.user_id}"]`)?.focus();
  toast('Saved ' + (a.display_name || a.name), 'ok');
  if (group && !(settings.groups || []).some((g) => g.toLowerCase() === group.toLowerCase())) {
    saveSettings(null, 'Saving…', (c) => ({ ...c, groups: [...(c.groups || []), group] })); // remember the group name
  }
};

// ---- menu actions ----
$('addBtn').onclick = async () => {
  const a = await run($('addBtn'), 'Waiting for login window…', () => invoke('add_account'));
  if (a) {
    accounts = [...accounts.filter((x) => x.user_id !== a.user_id), a];
    render();
    loadAvatars();
    refreshStatus();
    toast('Added ' + (a.display_name || a.name), 'ok');
  }
};

$('gridBtn').onclick = async () => {
  const n = await run($('gridBtn'), 'Arranging windows…', () => invoke('arrange_windows'));
  if (n === 0) toast('No Roblox windows open.', 'error');
  else if (n) toast('Arranged ' + n + (n > 1 ? ' windows.' : ' window.'), 'ok');
};

// confirm-then-run button: first click arms for 3 s (same pattern as Remove)
function confirmBtn(b, text, fn) {
  const l = b.querySelector('.lbl');
  b.onblur = () => { clearTimeout(b._t); b.classList.remove('arm'); l.textContent = text; };
  b.onclick = async () => {
    if (!b.classList.contains('arm')) {
      b.classList.add('arm');
      l.textContent = 'Confirm?';
      b._t = setTimeout(b.onblur, 3000);
      return;
    }
    b.onblur();
    await fn(b);
  };
}
const closeAll = async (b) => {
  const n = await run(b, 'Closing Roblox…', () => invoke('close_all_roblox'));
  if (n === 0) toast('No Roblox windows open.', 'error');
  else if (n) toast('Closed ' + n + (n > 1 ? ' windows.' : ' window.'), 'ok');
  dashRefresh();
};
confirmBtn($('closeBtn'), 'Close all Roblox', closeAll);
confirmBtn($('dClose'), 'Close all', closeAll);

$('lockNav').onclick = async () => {
  stopDash(); // windows sit above the page: release them before the lock screen
  await run($('lockNav'), 'Locking…', () => invoke('lock'));
  accounts = [];
  avCache.clear(); gameCache.clear(); gameTried.clear();
  closeSrv(false);
  statusMap.clear();
  groupFilter = '';
  window.Acc2?.reset();
  window.Drops?.reset();
  $('list').replaceChildren(); $('histList').replaceChildren(); $('stats').replaceChildren(); // no rows left in the hidden DOM
  hist = []; histTok++; closePops();
  closeEdit(false);
  settings = { auto_arrange: false, last_place: '', games: [], auto_rejoin: false, rejoin_accounts: [], private_servers: [], hotkeys: [], groups: [] };
  try { applySettings(); renderPresets(); } catch {} // clears private links/presets from the hidden DOM
  $('pwOld').value = $('pwNew').value = $('pwNew2').value = $('pwErr').textContent = ''; // no passwords left in the locked page
  showLock();
};

async function doLaunch(btn, offer, jobId) {
  // only accounts the user can see: selections hidden by search/filter must not launch
  const ids = shown().filter((a) => selected.has(a.user_id)).map((a) => a.user_id);
  if (!ids.length) {
    return offer ? toast('Select accounts on the Accounts page first.', 'error', { label: 'Go to Accounts', fn: () => showPage('acc') })
      : toast(selected.size ? 'Selected accounts are hidden by search or filter.' : 'Select an account first.', 'error');
  }
  const place = $('place').value.trim(); // backend takes a String; '' = no place
  const follow = $('friend').value.trim().replace(/^@/, '');
  return launchIds(btn, ids, place, $('sameSrv').checked, follow, jobId);
}
async function launchIds(btn, ids, place, sameServer, follow, jobId, quiet) {
  const errs = await run(btn, 'Launching…', () => invoke('launch_accounts', { userIds: ids, place, sameServer, follow, ...(jobId ? { jobId } : {}) }));
  try { settings = await invoke('get_settings'); applySettings(); } catch {}
  if (!errs) return;
  if (errs.length) toast(errs.join('\n'), 'error');
  else if (!quiet) toast('Launched ' + ids.length + (ids.length > 1 ? ' accounts.' : ' account.'), 'ok');
  if (errs.length < ids.length) showPage('dash'); // at least one started
}
$('launchBtn').onclick = () => doLaunch($('launchBtn'), false);
$('dLaunch').onclick = () => doLaunch($('dLaunch'), true);

// launch options: same server / join a friend (a friend overrides the place)
const PLACE_PH = 'Place ID, game or private server link (optional)';
function syncOpts() {
  const f = $('friend').value.trim().replace(/^@/, '');
  $('optBtn').querySelector('.pip').hidden = !($('sameSrv').checked || f);
  $('place').disabled = $('starBtn').disabled = !!f;
  syncSrv();
  paintPrev();
  $('place').placeholder = f ? `Joining ${f} — place is ignored` : PLACE_PH;
  $('friendHelp').hidden = !f;
  document.querySelector('.bar').classList.toggle('follow', !!f);
}
$('optBtn').onclick = () => {
  const o = $('optRow');
  o.hidden = !o.hidden;
  $('optBtn').setAttribute('aria-expanded', String(!o.hidden));
  if (!o.hidden) $('sameSrv').focus();
};
$('sameSrv').onchange = $('friend').oninput = syncOpts;
$('friend').onkeydown = (e) => { if (e.key === 'Enter') $('launchBtn').click(); };

$('place').addEventListener('keydown', (e) => { if (e.key === 'Enter') $('launchBtn').click(); });

// ---- pages ----
function showPage(p) {
  $('pgAcc').hidden = p !== 'acc';
  $('pgSet').hidden = p !== 'set';
  $('pgDash').hidden = p !== 'dash';
  $('pgHist').hidden = p !== 'hist';
  closePops();
  if (p === 'hist') histLoad();
  for (const [id, on] of [['navAcc', p === 'acc'], ['navDash', p === 'dash'], ['navSet', p === 'set'], ['navHist', p === 'hist']]) {
    $(id).classList.toggle('active', on);
    on ? $(id).setAttribute('aria-current', 'page') : $(id).removeAttribute('aria-current');
  }
  document.body.classList.toggle('dash', p === 'dash');
  p === 'dash' ? startDash() : stopDash();
  if (p === 'acc' && !$('app').hidden && Date.now() - lastStat > 60000) refreshStatus();
}
$('navAcc').onclick = () => showPage('acc');
$('navDash').onclick = () => showPage('dash');
$('navSet').onclick = () => showPage('set');
$('navHist').onclick = () => showPage('hist');

// ---- dashboard (Roblox windows are docked over each tile body) ----
let clients = [], dashOn = false, dashSig = '', dashPoll = 0, dashBusy = false, expanded = null, layoutT = 0, passT = 0, dashPage = 0, dashPages = 1, gridSize = '';
const NS = 'http://www.w3.org/2000/svg';
const ST = { running: ['', 'Running'], loading: ['warn', 'Loading'], closed: ['bad', 'Closed'] };
const IC = {
  focus: 'M19 12a7 7 0 1 1-14 0 7 7 0 0 1 14 0zM12 2v4M12 18v4M2 12h4M18 12h4',
  expand: 'M4 9V4h5M20 9V4h-5M4 15v5h5M20 15v5h-5',
  collapse: 'M9 4v5H4M15 4v5h5M9 20v-5H4M15 20v-5h5',
  close: 'M6 6l12 12M18 6L6 18',
};
function tbtn(label, d, cls, fn) {
  const b = document.createElement('button');
  b.type = 'button';
  b.className = 'tb ' + cls;
  b.title = label;
  b.setAttribute('aria-label', label);
  const s = document.createElementNS(NS, 'svg'), p = document.createElementNS(NS, 'path');
  s.setAttribute('viewBox', '0 0 24 24');
  s.setAttribute('aria-hidden', 'true');
  p.setAttribute('d', d);
  s.append(p);
  b.append(s);
  b.onclick = fn;
  return b;
}
async function clientCmd(cmd, pid) {
  try { await invoke(cmd, { pid }); } catch (e) { toast(String(e), 'error'); }
  if (cmd === 'close_client') dashRefresh();
}

function dashRender() {
  const g = $('dGrid');
  const af = g.contains(document.activeElement) ? document.activeElement : null, fp = af?.closest('.tile')?.dataset.pid, fc = af?.classList[1];
  if (expanded !== null && !clients.some((c) => c.pid === expanded)) expanded = null;
  $('dEmpty').hidden = clients.length > 0;
  g.hidden = !clients.length;
  // Roblox won't shrink below a 802x631 frame, so only as many tiles as fit without overlap: the rest go on pages
  const dpr = window.devicePixelRatio || 1, GAP = 8, HEAD = 30;
  const maxC = Math.max(1, Math.floor((g.clientWidth + GAP) / (802 / dpr + GAP)));
  const maxR = Math.max(1, Math.floor((g.clientHeight + GAP) / (631 / dpr + HEAD + GAP)));
  const per = maxC * maxR, pages = Math.max(1, Math.ceil(clients.length / per));
  dashPages = pages;
  dashPage = Math.min(dashPage, pages - 1);
  const onPage = (i) => i >= dashPage * per && i < (dashPage + 1) * per;
  $('dPager').hidden = expanded !== null || pages < 2;
  $('dPage').textContent = `${dashPage + 1}/${pages}`;
  const n = expanded === null ? Math.min(per, clients.length - dashPage * per) : 1;
  let cols = Math.min(maxC, Math.ceil(Math.sqrt(n)));
  if (Math.ceil(n / cols) > maxR) cols = Math.min(maxC, Math.ceil(n / maxR));
  g.style.gridTemplateColumns = `repeat(${cols},minmax(0,1fr))`;
  g.style.gridTemplateRows = `repeat(${Math.max(1, Math.ceil(n / cols))},minmax(0,1fr))`;
  g.replaceChildren(...clients.map((c, i) => {
    const [cls, word] = ST[c.status] || ST.loading;
    const t = document.createElement('div');
    t.className = 'tile';
    t.dataset.pid = c.pid;
    t.hidden = expanded !== null ? expanded !== c.pid : !onPage(i);
    const h = document.createElement('div');
    h.className = 'th';
    const dot = document.createElement('i');
    dot.className = 'dot ' + cls;
    dot.setAttribute('role', 'img');
    dot.setAttribute('aria-label', word);
    const who = document.createElement('div');
    who.className = 'who';
    const b = document.createElement('b'), s = document.createElement('span');
    b.textContent = c.display_name || c.name || 'Roblox';
    s.textContent = c.name ? '@' + c.name : '';
    who.title = b.textContent + (s.textContent ? ' ' + s.textContent : '');
    who.append(b, s);
    const isX = expanded === c.pid;
    const toggle = () => {
      expanded = isX ? null : c.pid;
      dashRender();
      g.querySelector(`[data-pid="${c.pid}"] .e`)?.focus();
    };
    const rj = c.rejoin ? document.createElement('span') : null;
    if (rj) {
      const bad = c.rejoin === 'gave_up';
      rj.className = 'rj' + (bad ? ' bad' : '');
      rj.title = bad ? 'Stopped rejoining' : 'Auto-rejoin on';
      rj.setAttribute('role', 'img');
      rj.setAttribute('aria-label', rj.title);
      rj.append(icon(bad ? ICO.warn : ICO.loop));
    }
    const acc = c.user_id != null && accounts.find((a) => a.user_id === c.user_id), tav = document.createElement('div');
    tav.className = 'av sm';
    tav.setAttribute('aria-hidden', 'true');
    tav.textContent = acc ? initials(acc) : '?';
    if (acc) { tav.dataset.av = acc.user_id; withImg(tav, avCache.get(acc.user_id)); }
    const tm = document.createElement('span');
    tm.className = 'tm';
    tm.title = 'Session time';
    h.append(...[dot, tav, who, tm, rj].filter(Boolean),
      tbtn('Focus window', IC.focus, 'f', () => clientCmd('focus_client', c.pid)),
      tbtn(isX ? 'Back to grid' : 'Expand', isX ? IC.collapse : IC.expand, 'e', toggle),
      tbtn(c.status === 'closed' ? 'Dismiss' : 'Close window', IC.close, 'x', () => clientCmd('close_client', c.pid)));
    const body = document.createElement('div');
    body.className = 'tbody';
    body.textContent = c.status === 'closed' ? 'Closed' : c.status === 'loading' ? 'Loading…' : '';
    t.append(h, body);
    return t;
  }));
  if (fp && fc) g.querySelector(`[data-pid="${fp}"] .${fc}`)?.focus(); // keep keyboard focus across poll re-renders
  paintTimes();
  scheduleLayout();
  clearTimeout(passT); // second pass: frame borders read right after a restore can be stale
  passT = setTimeout(() => dashOn && sendLayout(), 600);
}

function sendLayout() {
  clearTimeout(layoutT);
  if (!dashOn) return;
  // Roblox won't go below a 802x631 frame: grow small tiles to that, centered, kept inside the grid (they overlap)
  const g = $('dGrid').getBoundingClientRect(), dpr = window.devicePixelRatio || 1, MW = 802 / dpr, MH = 631 / dpr;
  const clamp = (v, lo, hi) => Math.max(lo, Math.min(v, hi));
  const tiles = clients.map((c) => {
    const t = $('dGrid').querySelector(`[data-pid="${c.pid}"]`), r = t?.querySelector('.tbody')?.getBoundingClientRect();
    const visible = !!r && !t.hidden && c.status !== 'closed' && r.width > 0 && r.height > 0;
    if (!visible) return { pid: c.pid, x: 0, y: 0, w: 0, h: 0, visible };
    const w = Math.max(r.width, MW), h = Math.max(r.height, MH);
    const x = clamp(r.left - (w - r.width) / 2, g.left, g.right - w), y = clamp(r.top - (h - r.height) / 2, g.top, g.bottom - h);
    return { pid: c.pid, x: Math.round(x), y: Math.round(y), w: Math.round(w), h: Math.round(h), visible };
  });
  invoke('dock_layout', { tiles }).catch(() => {});
}
const scheduleLayout = () => { clearTimeout(layoutT); layoutT = setTimeout(sendLayout, 100); };
// a size change can change how many tiles fit per page: re-render (only when the size really changed, no loop)
new ResizeObserver(() => {
  const g = $('dGrid'), s = g.clientWidth + 'x' + g.clientHeight;
  if (dashOn && s !== gridSize) { gridSize = s; clients.length ? dashRender() : scheduleLayout(); }
}).observe($('dGrid'));
$('dPrev').onclick = () => { dashPage = Math.max(0, dashPage - 1); dashRender(); };
$('dNext').onclick = () => { dashPage++; dashRender(); };
window.addEventListener('resize', () => { if (dashOn) scheduleLayout(); });

async function dashRefresh() {
  if (!dashOn || dashBusy) return;
  dashBusy = true;
  try {
    const c = await invoke('list_clients');
    const sig = JSON.stringify(c.map((x) => [x.pid, x.status, x.name, x.display_name, x.rejoin]));
    if (dashOn) {
      secsAt = Date.now();
      if (sig !== dashSig) { dashSig = sig; clients = c; dashRender(); }
      else { clients = c; paintTimes(); } // same tiles: only the session clocks move
    }
  } catch {} finally { dashBusy = false; }
}
// session timer: "1h 04m" / "12m"; secs comes from each poll, between polls it is advanced locally
let secsAt = Date.now();
const fmtDur = (s) => { const m = Math.floor(s / 60); return m >= 60 ? `${Math.floor(m / 60)}h ${String(m % 60).padStart(2, '0')}m` : m < 1 ? '<1m' : m + 'm'; };
function paintTimes() {
  const add = Math.floor((Date.now() - secsAt) / 1000);
  for (const c of clients) {
    const el = $('dGrid').querySelector(`[data-pid="${c.pid}"] .tm`);
    if (!el) continue;
    const on = c.secs != null && c.status !== 'closed';
    el.hidden = !on;
    if (on) el.textContent = fmtDur(c.secs + add);
  }
}
setInterval(() => { if (dashOn) paintTimes(); }, 30000);
function startDash() {
  if (dashOn) return dashRefresh();
  dashOn = true;
  dashRefresh();
  dashPoll = setInterval(dashRefresh, 2000);
  scheduleLayout();
}
function stopDash() {
  if (!dashOn) return;
  dashOn = false;
  clearInterval(dashPoll);
  clearTimeout(layoutT);
  clearTimeout(passT);
  dashSig = '';
  expanded = null;
  invoke('undock_all').catch(() => {});
}
$('dDock').onclick = () => { sendLayout(); dashRefresh(); };
// fullscreen: sidebar hides on the Dashboard (CSS .fs.dash); layout is re-sent by the ResizeObserver
function setFs(on) {
  document.body.classList.toggle('fs', on);
  $('dFull').lastElementChild.lastElementChild.textContent = on ? 'Exit fullscreen' : 'Fullscreen';
}
async function toggleFs(force) {
  try {
    const w = window.__TAURI__.window.getCurrentWindow();
    const on = force ?? !(await w.isFullscreen());
    await w.setFullscreen(on);
    setFs(on);
  } catch (e) { toast(String(e), 'error'); }
}
$('dFull').onclick = () => toggleFs();
document.addEventListener('keydown', (e) => {
  if (e.key === 'F11') { e.preventDefault(); if (!$('app').hidden || document.body.classList.contains('fs')) toggleFs(); }
  else if (e.key === 'Escape' && document.body.classList.contains('fs') && !e.defaultPrevented && $('prePop').hidden && $('clrPop').hidden) toggleFs(false);
});
$('dAcc').onclick = () => showPage('acc');
$('dSw').onclick = () => invoke('toggle_switcher').catch((e) => toast(String(e), 'error'));

// ---- settings ----
let settings = { auto_arrange: false, last_place: '', games: [], auto_rejoin: false, rejoin_accounts: [], private_servers: [], hotkeys: [], groups: [] };
function applySettings() {
  $('autoArr').checked = !!settings.auto_arrange;
  $('lastPlace').value = settings.last_place || '';
  renderGames();
  renderPS();
  syncRejoin();
  syncHotkeys();
  renderGbar();
  if (!$('prePop').hidden) renderPresets();
  loadGames(gamesOf().map((g) => g.place));
}
async function loadSettings() {
  try { settings = await invoke('get_settings'); } catch (e) { return toast(String(e), 'error'); }
  applySettings();
  if (!$('place').value) { $('place').value = settings.last_place || ''; markChips(); }
}

// always read fresh settings first (a launch may have changed last_place), apply `edit`, save, refresh cache + UI
async function saveSettings(btn, status, edit, okMsg) {
  const s = await run(btn, status, async () => {
    const cur = await invoke('get_settings');
    return invoke('save_settings', { settings: edit(cur) });
  });
  if (s) { settings = s; applySettings(); if (okMsg) toast(okMsg, 'ok'); }
  return s;
}

$('autoArr').onchange = async (e) => {
  const on = e.target.checked;
  if (!(await saveSettings(null, 'Saving…', (c) => ({ ...c, auto_arrange: on })))) e.target.checked = !on;
};
$('placeSave').onclick = () => saveSettings($('placeSave'), 'Saving…', (c) => ({ ...c, last_place: $('lastPlace').value.trim() }), 'Default place saved.');
$('placeClear').onclick = () => saveSettings($('placeClear'), 'Saving…', (c) => ({ ...c, last_place: '' }), 'Default place cleared.');

$('pwForm').addEventListener('submit', async (e) => {
  e.preventDefault();
  const o = $('pwOld').value, n = $('pwNew').value;
  const bad = !o ? 'Enter your current password.'
    : n.length < 8 ? 'New password must be at least 8 characters.'
    : n !== $('pwNew2').value ? 'New passwords do not match.'
    : n === o ? 'New password must differ from the current one.' : '';
  $('pwErr').textContent = bad;
  if (bad) return toast(bad, 'error');
  let err = '';
  const ok = await run($('pwBtn'), 'Changing password…', async () => {
    try { await invoke('change_password', { oldPassword: o, newPassword: n }); return true; }
    catch (x) { err = String(x); toast(err, 'error'); }
  });
  if (err) $('pwErr').textContent = err;
  if (ok) { $('pwOld').value = $('pwNew').value = $('pwNew2').value = ''; toast('Password changed.', 'ok'); }
});

// ---- forgot password ----
$('forgotBtn').onclick = () => { $('resetBox').hidden = false; $('forgotBtn').hidden = true; $('delTxt').focus(); };
$('resetCancel').onclick = () => { $('resetBox').hidden = true; $('forgotBtn').hidden = false; $('delTxt').value = ''; $('resetBtn').disabled = true; };
$('delTxt').oninput = () => { $('resetBtn').disabled = $('delTxt').value !== 'DELETE'; };
$('delTxt').onkeydown = (e) => { if (e.key === 'Enter') e.preventDefault(); };
$('resetBtn').onclick = async () => {
  if ($('delTxt').value !== 'DELETE') return;
  const ok = await run($('resetBtn'), 'Deleting…', async () => { await invoke('reset_all'); return true; });
  if (!ok) return;
  window.Drops?.reset();
  needsSetup = true;
  $('lockErr').textContent = '';
  showLock();
  toast('All accounts deleted. Create a new master password.', 'ok');
};

// ---- saved games ----
const gamesOf = () => settings.games || [];
function markChips() {
  const v = $('place').value.trim();
  document.querySelectorAll('#chips .chip').forEach((c) => c.setAttribute('aria-pressed', String(!!v && c.dataset.place === v)));
  syncSrv();
  clearTimeout(prevT);
  paintPrev();
  prevT = setTimeout(() => loadGames([v]), 500);
}
let prevT = 0;
// small preview (icon + real name) under the launch dock when the place field holds a known game
function paintPrev() {
  const g = gameOf($('place').value), p = $('placePrev');
  p.hidden = !g || !!$('friend').value.trim();
  if (!g) return;
  p.querySelector('b').textContent = g.name;
  p.querySelector('span').textContent = 'Place ' + g.place_id;
  const ic = p.querySelector('.gico');
  ic.replaceChildren();
  withImg(ic, g.icon);
}
const syncSrv = () => { $('srvBtn').disabled = !placeIdOf($('place').value) || !!$('friend').value.trim(); };
function renderGames() {
  const g = gamesOf();
  const all = [...g.map((x) => ({ name: x.name, place: x.place })), ...(settings.private_servers || []).map((x) => ({ name: x.name, place: x.link, priv: true }))];
  $('chips').replaceChildren(...all.map((x) => {
    const c = document.createElement('button');
    c.type = 'button';
    c.className = 'chip' + (x.priv ? ' priv' : '');
    const g = x.priv ? null : gameOf(x.place);
    if (g) { const ic = document.createElement('i'); ic.className = 'gico'; withImg(ic, g.icon); c.append(ic); }
    c.append(x.name);
    c.dataset.place = x.place;
    c.title = g ? `${g.name} (${x.place})` : x.place;
    c.onclick = () => { $('friend').value = ''; syncOpts(); $('place').value = x.place; markChips(); };
    return c;
  }));
  $('chips').hidden = !all.length;
  $('gamesEmpty').hidden = !!g.length;
  $('gamesList').replaceChildren(...g.map((x, i) => {
    const row = document.createElement('div');
    row.className = 'gi';
    const who = document.createElement('div');
    who.className = 'who';
    const b = document.createElement('b'), s = document.createElement('span');
    b.textContent = x.name;
    s.textContent = x.place;
    who.append(b, s);
    const rm = document.createElement('button');
    rm.className = 'rm';
    rm.textContent = 'Remove';
    rm.setAttribute('aria-label', 'Remove ' + x.name);
    rm.onclick = () => saveSettings(rm, 'Removing…', (c) => ({ ...c, games: (c.games || []).filter((_, j) => j !== i) }), 'Removed ' + x.name + '.');
    row.append(who, rm);
    return row;
  }));
  markChips();
}
$('place').addEventListener('input', markChips);
const closeName = () => { $('nameRow').hidden = true; };
$('starBtn').onclick = () => {
  if (!$('place').value.trim()) return toast('Enter a place ID or game link first.', 'error');
  $('nameRow').hidden = false;
  $('gameName').value = 'Game ' + (gamesOf().length + 1);
  $('gameName').focus();
  $('gameName').select();
};
$('gameNo').onclick = () => { closeName(); $('place').focus(); };
$('gameName').onkeydown = (e) => { if (e.key === 'Escape') $('gameNo').click(); };
$('nameRow').addEventListener('submit', async (e) => {
  e.preventDefault();
  const place = $('place').value.trim(), name = $('gameName').value.trim() || 'Game ' + (gamesOf().length + 1);
  if (!place) return toast('Enter a place ID or game link first.', 'error');
  if (await saveSettings($('gameOk'), 'Saving…', (c) => ({ ...c, games: [...(c.games || []), { name, place }] }), 'Saved ' + name + '.')) closeName();
});

// ---- server browser ----
const srv = { place: '', cursor: null, small: false, token: 0, loading: false };
function paintSrvHead() {
  if ($('srvModal').hidden) return;
  const g = gameOf(srv.place);
  $('srvTitle').textContent = g ? g.name : 'Place ' + placeIdOf(srv.place);
  $('srvIco').replaceChildren();
  withImg($('srvIco'), g?.icon);
}
async function loadServers(more) {
  const tok = ++srv.token;
  srv.loading = true;
  $('srvRef').classList.add('busy');
  $('srvMore').disabled = true;
  $('srvErr').textContent = '';
  if (!more) { $('srvList').replaceChildren(); $('srvEmpty').hidden = true; $('srvMore').hidden = true; srv.cursor = null; }
  $('srvList').setAttribute('aria-busy', 'true');
  try {
    const r = await invoke('list_servers', { place: srv.place, cursor: more ? srv.cursor : null, smallFirst: srv.small });
    if (tok !== srv.token) return;
    srv.cursor = r.next_cursor || null;
    $('srvList').append(...r.servers.map(srvRow));
    $('srvEmpty').hidden = !!$('srvList').children.length;
  } catch (e) {
    if (tok === srv.token) $('srvErr').textContent = String(e);
  } finally {
    if (tok === srv.token) {
      srv.loading = false;
      $('srvRef').classList.remove('busy');
      $('srvList').removeAttribute('aria-busy');
      $('srvMore').hidden = !srv.cursor;
      $('srvMore').disabled = false;
    }
  }
}
function srvRow(s) {
  const row = document.createElement('div'), pl = document.createElement('div'), bar = document.createElement('i'), fill = document.createElement('i'), n = document.createElement('b');
  row.className = 'srow';
  pl.className = 'pl';
  bar.className = 'pbar';
  fill.style.width = Math.min(100, s.max_players ? (100 * s.playing) / s.max_players : 0) + '%';
  bar.append(fill);
  n.textContent = `${s.playing}/${s.max_players}`;
  pl.append(n, bar);
  const stat = (v, u, cls) => { const e = document.createElement('span'); e.className = 'ms ' + cls; e.textContent = v == null ? '—' : Math.round(v) + ' ' + u; return e; };
  const j = document.createElement('button');
  j.type = 'button';
  j.className = 'btn primary';
  j.textContent = 'Join with selected';
  j.title = 'Server ' + s.id;
  j.onclick = () => { closeSrv(false); doLaunch($('launchBtn'), false, s.id); };
  row.append(pl, stat(s.ping, 'ms', 'p'), stat(s.fps, 'fps', 'f'), j);
  return row;
}
function openSrv() {
  if ($('srvBtn').disabled) return;
  srv.place = $('place').value.trim();
  $('srvModal').hidden = false;
  paintSrvHead();
  loadGames([srv.place]);
  loadServers(false);
  $('srvX').focus();
}
function closeSrv(refocus) {
  if ($('srvModal').hidden) return;
  $('srvModal').hidden = true;
  srv.token++;
  if (refocus && $('srvBtn').isConnected) $('srvBtn').focus();
}
function srvSort(small) {
  srv.small = small;
  $('srvBig').setAttribute('aria-pressed', String(!small));
  $('srvSmall').setAttribute('aria-pressed', String(small));
  loadServers(false);
}
$('srvBtn').onclick = openSrv;
$('srvX').onclick = () => closeSrv(true);
$('srvModal').addEventListener('pointerdown', (e) => { if (e.target === $('srvModal')) closeSrv(true); });
$('srvBig').onclick = () => srvSort(false);
$('srvSmall').onclick = () => srvSort(true);
$('srvRef').onclick = () => loadServers(false);
$('srvMore').onclick = () => loadServers(true);
$('srvModal').addEventListener('keydown', (e) => {
  if (e.key === 'Escape') { e.preventDefault(); e.stopPropagation(); closeSrv(true); }
  else if (e.key === 'Tab') { // focus trap
    const f = [...$('srvModal').querySelectorAll('button:not(:disabled):not([hidden])')];
    if (!f.length) return;
    const first = f[0], last = f[f.length - 1];
    if (!$('srvModal').contains(document.activeElement)) { e.preventDefault(); first.focus(); }
    else if (e.shiftKey && document.activeElement === first) { e.preventDefault(); last.focus(); }
    else if (!e.shiftKey && document.activeElement === last) { e.preventDefault(); first.focus(); }
  }
});

// ---- auto-rejoin ----
function buildRejoin() {
  const box = $('rjBox');
  box.replaceChildren(...accounts.map((a) => {
    const lab = document.createElement('label');
    lab.className = 'check ck';
    const cb = document.createElement('input');
    cb.type = 'checkbox';
    cb.dataset.id = a.user_id;
    cb.setAttribute('aria-label', 'Rejoin ' + (a.display_name || a.name));
    const bx = document.createElement('i'), who = document.createElement('div'), b = document.createElement('b');
    bx.className = 'box';
    who.className = 'who';
    b.textContent = a.display_name || a.name;
    who.append(b);
    const rav = document.createElement('div');
    rav.className = 'av sm';
    rav.setAttribute('aria-hidden', 'true');
    rav.textContent = initials(a);
    rav.dataset.av = a.user_id;
    withImg(rav, avCache.get(a.user_id));
    lab.append(cb, bx, rav, who);
    cb.onchange = async () => {
      const on = cb.checked;
      const ok = await saveSettings(null, 'Saving…', (c) => ({ ...c, rejoin_accounts: on ? [...new Set([...(c.rejoin_accounts || []), a.user_id])] : (c.rejoin_accounts || []).filter((x) => x !== a.user_id) }));
      if (!ok) syncRejoin();
    };
    return lab;
  }));
  syncRejoin();
}
function syncRejoin() {
  $('rjOn').checked = !!settings.auto_rejoin;
  const sel = new Set((settings.rejoin_accounts || []).map(String));
  $('rjBox').querySelectorAll('input').forEach((cb) => { cb.checked = sel.has(cb.dataset.id); });
}
$('rjOn').onchange = async (e) => {
  const on = e.target.checked;
  if (!(await saveSettings(null, 'Saving…', (c) => ({ ...c, auto_rejoin: on }), on ? 'Auto-rejoin on.' : 'Auto-rejoin off.'))) e.target.checked = !on;
};

// ---- private servers ----
function renderPS() {
  const l = settings.private_servers || [];
  $('psEmpty').hidden = !!l.length;
  $('psList').replaceChildren(...l.map((x, i) => {
    const row = document.createElement('div');
    row.className = 'gi';
    const who = document.createElement('div');
    who.className = 'who';
    const b = document.createElement('b'), s = document.createElement('span');
    b.textContent = x.name;
    s.textContent = x.link;
    s.title = x.link;
    who.append(b, s);
    const rm = document.createElement('button');
    rm.className = 'rm';
    rm.textContent = 'Remove';
    rm.setAttribute('aria-label', 'Remove ' + x.name);
    rm.onclick = () => saveSettings(rm, 'Removing…', (c) => ({ ...c, private_servers: (c.private_servers || []).filter((_, j) => j !== i) }), 'Removed ' + x.name + '.');
    row.append(who, rm);
    return row;
  }));
}
$('psForm').addEventListener('submit', async (e) => {
  e.preventDefault();
  const link = $('psLink').value.trim(), n = (settings.private_servers || []).length + 1, name = $('psName').value.trim() || 'Private ' + n;
  if (!link) return toast('Paste a private server link first.', 'error');
  if (await saveSettings($('psAdd'), 'Saving…', (c) => ({ ...c, private_servers: [...(c.private_servers || []), { name, link }] }), 'Saved ' + name + '.')) $('psName').value = $('psLink').value = '';
});

// ---- hotkeys ----
const HK = [['next_page', 'Next page'], ['prev_page', 'Previous page'], ['focus_next', 'Focus next window'], ['close_all', 'Close all Roblox'], ['toggle_switcher', 'Switcher bar']];
const hkEls = {};
const hkOf = (id) => (settings.hotkeys || []).find((h) => h.action === id)?.keys || '';
const NAMED = { ArrowLeft: 'Left', ArrowRight: 'Right', ArrowUp: 'Up', ArrowDown: 'Down', PageUp: 'PageUp', PageDown: 'PageDown', Home: 'Home', End: 'End', Space: 'Space' };
function keyName(code) {
  let m;
  if ((m = /^Key([A-Z])$/.exec(code)) || (m = /^Digit(\d)$/.exec(code))) return m[1];
  if ((m = /^F(\d{1,2})$/.exec(code)) && +m[1] >= 1 && +m[1] <= 24) return code;
  return NAMED[code] || '';
}
function paintHk(id) {
  const { btn } = hkEls[id], k = hkOf(id);
  btn.classList.remove('cap');
  btn.classList.toggle('off', !k);
  btn.textContent = k || 'Not set';
}
function syncHotkeys() {
  if (!hkEls.next_page) {
    $('hkList').replaceChildren(...HK.map(([id, label]) => {
      const w = document.createElement('div'), k = document.createElement('div'), sp = document.createElement('span'), btn = document.createElement('button'), err = document.createElement('p');
      w.className = 'kr';
      k.className = 'k';
      sp.textContent = label;
      btn.type = 'button';
      btn.className = 'kc';
      btn.setAttribute('aria-label', `${label} shortcut`);
      err.className = 'err';
      err.setAttribute('role', 'alert');
      hkEls[id] = { btn, err };
      btn.onclick = () => { btn.classList.add('cap'); btn.textContent = 'Press keys…'; err.textContent = ''; };
      btn.onblur = () => paintHk(id);
      btn.onkeydown = (e) => {
        if (!btn.classList.contains('cap')) return;
        if (e.key === 'Tab' && !e.ctrlKey && !e.altKey && !e.metaKey) return;
        e.preventDefault();
        e.stopPropagation();
        if (['Control', 'Alt', 'Shift', 'Meta'].includes(e.key)) return;
        if (e.key === 'Escape' || e.key === 'Backspace') return setHotkey(id, '');
        const key = keyName(e.code), mods = [e.ctrlKey && 'Ctrl', e.altKey && 'Alt', e.shiftKey && 'Shift', e.metaKey && 'Win'].filter(Boolean);
        const bad = !key ? 'That key is not supported.' : !mods.length ? 'Add Ctrl, Alt, Shift or Win.' : '';
        if (bad) { err.textContent = bad; return paintHk(id); }
        const keys = [...mods, key].join('+'), dup = HK.find(([o]) => o !== id && hkOf(o).toLowerCase() === keys.toLowerCase());
        if (dup) { err.textContent = 'Already used by ' + dup[1] + '.'; return paintHk(id); }
        setHotkey(id, keys);
      };
      k.append(sp, btn);
      w.append(k, err);
      return w;
    }));
  }
  HK.forEach(([id]) => { if (!hkEls[id].btn.classList.contains('cap')) paintHk(id); });
}
async function setHotkey(id, keys) {
  const s = await saveSettings(null, 'Saving…', (c) => ({ ...c, hotkeys: HK.map(([a]) => ({ action: a, keys: a === id ? keys : (c.hotkeys || []).find((h) => h.action === a)?.keys || '' })) }));
  paintHk(id);
  if (!s) return;
  let fails = [];
  try { fails = await invoke('apply_hotkeys'); } catch (e) { fails = [['all', String(e)]]; }
  HK.forEach(([a]) => { hkEls[a].err.textContent = ''; });
  for (const [a, why] of fails) {
    if (hkEls[a]) hkEls[a].err.textContent = ((w) => w[0].toUpperCase() + w.slice(1))(String(why || 'failed')) + '.';
    else toast('Hotkeys: ' + why, 'error');
  }
}
let closeArmAt = 0, lastFocused = null;
async function onHotkey(act) {
  if (act === 'toggle_switcher') return invoke('toggle_switcher').catch((e) => toast(String(e), 'error')); // bar needs no unlock
  if ($('app').hidden) return;
  if (act === 'close_all') {
    if (Date.now() - closeArmAt < 3000) { closeArmAt = 0; return closeAll($('dClose')); }
    closeArmAt = Date.now();
    return toast('Press again to close all Roblox');
  }
  if (!dashOn) {
    showPage('dash');
    await new Promise((r) => setTimeout(r, 0));
    for (let n = 0; dashBusy && n < 20; n++) await new Promise((r) => setTimeout(r, 60));
  }
  if (act === 'next_page' || act === 'prev_page') {
    dashPage = Math.max(0, Math.min(dashPages - 1, dashPage + (act === 'next_page' ? 1 : -1)));
    expanded = null;
    dashRender();
  } else if (act === 'focus_next') {
    const vis = [...$('dGrid').querySelectorAll('.tile:not([hidden])')].map((t) => +t.dataset.pid).filter((p) => clients.some((c) => c.pid === p && c.status !== 'closed'));
    if (!vis.length) return;
    lastFocused = vis[(vis.indexOf(lastFocused) + 1) % vis.length];
    invoke('focus_client', { pid: lastFocused }).catch(() => {});
  }
}

// ---- popovers (presets, clear history) ----
function closePops() {
  $('prePop').hidden = $('clrPop').hidden = true;
  $('preBtn').setAttribute('aria-expanded', 'false');
}
function placePop(p, btn, above) {
  p.hidden = false;
  const r = btn.getBoundingClientRect(), w = p.offsetWidth;
  p.style.left = Math.max(8, Math.min(r.right - w, innerWidth - w - 8)) + 'px';
  if (above) { p.style.top = 'auto'; p.style.bottom = innerHeight - r.top + 8 + 'px'; p.style.maxHeight = Math.max(160, r.top - 16) + 'px'; }
  else { p.style.bottom = 'auto'; p.style.top = Math.min(r.bottom + 6, innerHeight - p.offsetHeight - 8) + 'px'; }
}
document.addEventListener('pointerdown', (e) => { if (!e.target.closest('#prePop,#clrPop,#preBtn,#histClr')) closePops(); });
document.addEventListener('keydown', (e) => {
  if (e.key !== 'Escape' || ($('prePop').hidden && $('clrPop').hidden)) return;
  const b = $('prePop').hidden ? $('histClr') : $('preBtn');
  closePops();
  b.focus();
});

// ---- launch presets ----
const presetsOf = () => settings.presets || [];
let preEdit = -1; // index being renamed; -1 = saving a new preset
function renderPresets() {
  const l = presetsOf();
  $('preEmpty').hidden = !!l.length;
  $('preList').replaceChildren(...l.map((p, i) => {
    const row = document.createElement('div'), go = document.createElement('button'), b = document.createElement('b'), s = document.createElement('span');
    row.className = 'pr';
    row.setAttribute('role', 'listitem');
    go.type = 'button';
    go.className = 'go';
    const n = (p.user_ids || []).length, g = gameOf(p.place || '');
    b.textContent = p.name;
    s.textContent = `${n} account${n === 1 ? '' : 's'} · ` + (p.follow ? 'joins @' + p.follow : p.place ? (g ? g.name : p.place) : 'no place') + (p.same_server ? ' · same server' : '');
    go.title = 'Launch ' + p.name;
    go.append(b, s);
    go.onclick = () => launchPreset(p);
    const ed = document.createElement('button');
    ed.type = 'button';
    ed.className = 'ed';
    ed.title = 'Rename';
    ed.setAttribute('aria-label', 'Rename ' + p.name);
    ed.append(icon(ICO.pencil));
    ed.onclick = () => preForm(i);
    const rm = document.createElement('button');
    rm.type = 'button';
    rm.className = 'rm';
    rm.textContent = 'Delete';
    rm.setAttribute('aria-label', 'Delete ' + p.name);
    let t;
    rm.onblur = () => { clearTimeout(t); rm.classList.remove('arm'); rm.textContent = 'Delete'; };
    rm.onclick = () => {
      if (!rm.classList.contains('arm')) { rm.classList.add('arm'); rm.textContent = 'Confirm?'; t = setTimeout(rm.onblur, 3000); return; }
      clearTimeout(t);
      saveSettings(rm, 'Removing…', (c) => ({ ...c, presets: (c.presets || []).filter((_, j) => j !== i) }), 'Deleted preset ' + p.name + '.');
    };
    row.append(go, ed, rm);
    return row;
  }));
}
async function launchPreset(p) {
  const have = new Set(accounts.map((a) => a.user_id)), ids = (p.user_ids || []).filter((id) => have.has(id));
  if (!ids.length) return toast(`Preset ${p.name} has no saved accounts left.`, 'error');
  closePops();
  toast(`Launching preset ${p.name} (${ids.length} account${ids.length > 1 ? 's' : ''})`);
  await launchIds($('launchBtn'), ids, p.place || '', !!p.same_server, p.follow || '', null, true);
}
function preForm(i) {
  preEdit = i;
  $('preForm').hidden = false;
  $('preNew').hidden = true;
  $('preName').value = i >= 0 ? presetsOf()[i].name : 'Preset ' + (presetsOf().length + 1);
  $('preName').focus();
  $('preName').select();
}
const preFormClose = () => { $('preForm').hidden = true; $('preNew').hidden = false; };
$('preBtn').onclick = () => {
  if (!$('prePop').hidden) return closePops();
  closePops();
  renderPresets();
  preFormClose();
  $('preBtn').setAttribute('aria-expanded', 'true');
  placePop($('prePop'), $('preBtn'), true);
};
$('preNew').onclick = () => {
  if (!selected.size) return toast('Select accounts on the Accounts page first.', 'error');
  preForm(-1);
};
$('preNo').onclick = () => { preFormClose(); $('preNew').focus(); };
$('preName').onkeydown = (e) => { if (e.key === 'Escape') { e.stopPropagation(); $('preNo').click(); } };
$('preForm').addEventListener('submit', async (e) => {
  e.preventDefault();
  const name = $('preName').value.trim(), i = preEdit;
  if (!name) return;
  const ids = accounts.filter((a) => selected.has(a.user_id)).map((a) => a.user_id);
  const place = $('place').value.trim(), same_server = $('sameSrv').checked, follow = $('friend').value.trim().replace(/^@/, '');
  const ok = await saveSettings($('preOk'), 'Saving…', (c) => {
    const l = [...(c.presets || [])];
    if (i >= 0 && l[i]) l[i] = { ...l[i], name }; else l.push({ name, user_ids: ids, place, same_server, follow });
    return { ...c, presets: l };
  }, i >= 0 ? 'Renamed preset.' : 'Saved preset ' + name + '.');
  if (ok) { renderPresets(); preFormClose(); }
});

// ---- history ----
const HKIND = {
  launch: ['Launched', 'M8 5.5v13l10.5-6.5z', ''],
  ended: ['Ended', 'M7 7h10v10H7z', 'dim'],
  rejoin: ['Rejoined', ICO.loop, 'ok'],
  rejoin_failed: ['Rejoin failed', ICO.warn, 'warn'],
  gave_up: ['Gave up', ICO.warn, 'warn'],
  closed: ['Closed', 'M6 6l12 12M18 6L6 18', 'dim'],
  crash: ['Crashed', ICO.warn, 'warn'],
  login_expired: ['Login expired', ICO.warn, 'warn'],
  relogin: ['Re-logged in', ICO.loop, 'ok'],
  drop: ['Drop', 'M12 4l2.5 5.5L20 10l-4 4 1 6-5-3-5 3 1-6-4-4 5.5-.5z', 'ok'],
};
const HFILT = [['all', 'All', null], ['launch', 'Launches', ['launch', 'rejoin']], ['prob', 'Problems', ['rejoin_failed', 'gave_up', 'crash', 'login_expired']]];
let hist = [], histFilter = 'all', histTok = 0;
function fmtWhen(ts) {
  const d = new Date(ts * 1000), n = new Date(), day = (x) => new Date(x.getFullYear(), x.getMonth(), x.getDate()).getTime();
  const hm = d.toLocaleTimeString([], { hour: '2-digit', minute: '2-digit' }), diff = Math.round((day(n) - day(d)) / 864e5);
  return diff === 0 ? 'Today ' + hm : diff === 1 ? 'Yesterday ' + hm : d.toLocaleDateString([], { month: 'short', day: 'numeric' }) + ' ' + hm;
}
async function histLoad() {
  if ($('app').hidden) return;
  const tok = ++histTok;
  try {
    const r = await invoke('get_history', { limit: 200 });
    if (tok !== histTok || $('app').hidden) return;
    hist = r || [];
  } catch (e) { return toast(String(e), 'error'); }
  histRender();
}
function histRender() {
  const kinds = HFILT.find((f) => f[0] === histFilter)[2], rows = hist.filter((h) => !kinds || kinds.includes(h.kind));
  $('histF').replaceChildren(...HFILT.map(([k, label]) => {
    const c = document.createElement('button');
    c.type = 'button';
    c.className = 'chip';
    c.textContent = label;
    c.setAttribute('aria-pressed', String(histFilter === k));
    c.onclick = () => { histFilter = k; histRender(); };
    return c;
  }));
  $('histClr').disabled = !hist.length;
  $('histMeta').textContent = hist.length ? `${hist.length} event${hist.length > 1 ? 's' : ''}` : '';
  $('histEmpty').hidden = rows.length > 0;
  $('histEmpty').textContent = hist.length ? 'Nothing matches this filter.' : 'No history yet — launches and rejoins show up here.';
  $('histList').replaceChildren(...rows.map((h) => {
    const [word, d, cls] = HKIND[h.kind] || [h.kind, ICO.pencil, 'dim'];
    const row = document.createElement('div'), av = document.createElement('div'), who = document.createElement('div'), b = document.createElement('b'), s = document.createElement('span'), k = document.createElement('span'), w = document.createElement('time');
    row.className = 'hrow';
    av.className = 'av sm';
    av.setAttribute('aria-hidden', 'true');
    av.textContent = initials({ name: h.name });
    av.style.setProperty('--h', 250 + (Number(h.user_id) || 0) * 37 % 70);
    if (h.user_id != null) { av.dataset.av = h.user_id; withImg(av, avCache.get(h.user_id)); }
    who.className = 'who';
    b.textContent = h.name || 'Unknown';
    s.textContent = h.detail || '';
    who.append(b, s);
    k.className = 'hk ' + cls;
    k.append(icon(d), word);
    w.textContent = fmtWhen(h.ts);
    w.dateTime = new Date(h.ts * 1000).toISOString();
    row.append(av, who, k, w);
    return row;
  }));
}
$('histClr').onclick = () => { closePops(); placePop($('clrPop'), $('histClr'), false); $('clrNo').focus(); };
$('clrNo').onclick = () => { closePops(); $('histClr').focus(); };
$('clrOk').onclick = async () => {
  const ok = await run($('clrOk'), 'Clearing…', async () => { await invoke('clear_history'); return true; });
  closePops();
  if (!ok) return;
  hist = [];
  histRender();
  document.dispatchEvent(new Event('histcleared'));
  toast('History cleared.', 'ok');
};

// ---- updates (never blocks the app) ----
let updShown = false;
const updLater = new Set();
async function checkUpdate() {
  if (updShown) return;
  let u;
  try { u = await invoke('check_update'); } catch { return; }
  if (!u || updLater.has(u.version)) return;
  updShown = true;
  const t = document.createElement('div'), c = document.createElement('div'), p = document.createElement('p'), a = document.createElement('div');
  t.className = 'toast upd';
  t.setAttribute('role', 'status');
  c.className = 'upc';
  p.textContent = 'Update v' + String(u.version).replace(/^v/, '') + ' available';
  const note = String(u.notes || '').trim().split('\n')[0].slice(0, 120);
  const sm = document.createElement('small');
  sm.textContent = note;
  if (note) p.append(sm);
  a.className = 'acts2';
  const now = document.createElement('button'), later = document.createElement('button');
  now.className = 'act';
  now.textContent = 'Update now';
  later.className = 'act later';
  later.textContent = 'Later';
  later.onclick = () => { updLater.add(u.version); updShown = false; t.classList.add('out'); setTimeout(() => t.remove(), 300); };
  now.onclick = async () => {
    t.classList.add('busy2');
    now.disabled = later.disabled = true; // CSS blocks clicks only; keyboard could start a 2nd install
    now.textContent = 'Installing…';
    sm.textContent = 'Downloading. The app restarts when done.';
    if (!sm.isConnected) p.append(sm);
    window.updOverlay?.show(u.version);
    try { await invoke('install_update'); }
    catch (e) { window.updOverlay?.hide(); t.classList.remove('busy2'); now.disabled = later.disabled = false; now.textContent = 'Update now'; sm.textContent = note; toast(String(e), 'error'); }
  };
  a.append(now, later);
  c.append(p, a);
  t.append(c);
  $('toasts').append(t);
}

// ---- boot ----
(async () => {
  try {
    const info = await invoke('startup_info'); // first: a failed listener must not hide the first-run setup screen
    const ev = window.__TAURI__.event;
    const on = async (n, f) => { try { await ev.listen(n, f); } catch (e) { console.error('listen ' + n, e); } };
    await on('status', (e) => setStatus(String(e.payload)));
    await on('hotkey', (e) => onHotkey(String(e.payload)));
    await on('rejoined', (e) => toast('Rejoined ' + e.payload, 'ok'));
    await on('history', () => { if (!$('pgHist').hidden) histLoad(); });
    // tray hide: backend already parked the docked windows; stop polling so nothing re-docks onto a hidden window
    await on('window_hidden', () => { closePops(); stopDash(); });
    await on('window_shown', () => { if (!$('app').hidden && !$('pgDash').hidden) startDash(); });
    needsSetup = info.needs_setup;
    showLock();
    if (info.multi_instance_warning) toast(info.multi_instance_warning, 'error');
    checkUpdate();
    setInterval(checkUpdate, 6 * 3600 * 1000);
  } catch (e) {
    showLock();
    toast(String(e), 'error');
  }
})();

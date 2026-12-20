'use strict';
// v1.2: update-progress overlay, launch/start-up/background settings cards, password strength meter.
// Standalone: touches app.js globals (toast, settings) only at event time.
(() => {
  const invoke = window.__TAURI__.core.invoke;
  const $ = (id) => document.getElementById(id);
  const el = (tag, cls, txt) => { const n = document.createElement(tag); if (cls) n.className = cls; if (txt != null) n.textContent = txt; return n; };

  // ---------- 1. update overlay ----------
  const ov = el('div', 'upo'), box = el('div', 'upb');
  ov.hidden = true; ov.setAttribute('role', 'dialog'); ov.setAttribute('aria-modal', 'true'); ov.setAttribute('aria-labelledby', 'upoT'); ov.setAttribute('aria-busy', 'true');
  const logo = el('img', 'logo big upl'); logo.src = 'img/logo.png'; logo.alt = '';
  const title = el('h2', '', 'Updating…'); title.id = 'upoT';
  const bar = el('div', 'upbar'), fill = el('i'); bar.append(fill); bar.setAttribute('role', 'progressbar'); bar.setAttribute('aria-valuemin', '0'); bar.setAttribute('aria-valuemax', '100');
  const meta = el('p', 'upm muted'), pct = el('b'), mb = el('span');
  meta.append(pct, mb);
  meta.setAttribute('aria-live', 'polite');
  const stage = el('p', 'ups muted', 'Downloading…');
  box.tabIndex = -1;
  box.append(logo, title, bar, meta, stage); ov.append(box); document.body.append(ov);
  ov.addEventListener('keydown', (e) => { if (e.key === 'Tab') { e.preventDefault(); box.focus(); } else if (e.key === 'Escape') e.preventDefault(); });
  let ver = '', prevFocus = null;

  const upo = window.updOverlay = {
    show(v) {
      if (v) ver = String(v).replace(/^v/, '');
      title.textContent = ver ? 'Updating to v' + ver : 'Updating…';
      if (!ov.hidden) return;
      prevFocus = document.activeElement;
      ov.hidden = false; this.set({ stage: 'downloading', done: 0, total: null });
      box.focus();
    },
    hide() { ov.hidden = true; if (prevFocus && prevFocus.isConnected) prevFocus.focus(); },
    set({ stage: s, done, total }) {
      const inst = s === 'installing', det = !inst && total > 0;
      const p = det ? Math.min(100, Math.round((done / total) * 100)) : inst ? 100 : 0;
      ov.classList.toggle('ind', !det && !inst); ov.classList.toggle('inst', inst);
      fill.style.width = p + '%';
      bar.setAttribute('aria-valuenow', det || inst ? p : ''); if (!det && !inst) bar.removeAttribute('aria-valuenow');
      const m = (n) => (n / 1048576).toFixed(1);
      pct.textContent = det ? p + '%' : '';
      mb.textContent = inst ? '' : det ? m(done) + ' / ' + m(total) + ' MB' : done > 0 ? m(done) + ' MB' : '';
      stage.textContent = inst ? 'Installing… the app will restart' : 'Downloading…';
    },
  };
  window.__TAURI__.event?.listen('update_progress', (e) => { const p = e.payload || {}; upo.show(); upo.set(p); });

  // ---------- 2. settings cards ----------
  const icon = (d) => `<i class="si" aria-hidden="true"><svg viewBox="0 0 24 24">${d}</svg></i>`;
  const card = (html) => { const c = document.createElement('div'); c.className = 'glass sc'; c.innerHTML = html; return c; };
  const sw = (id, label, note) => `<label class="sw"><input id="${id}" type="checkbox"><i class="knob"></i><span>${label}${note ? `<small class="swn">${note}</small>` : ''}</span></label>`;

  const lc = card(`<div class="sch">${icon('<path d="M5 4l14 8-14 8z"/>')}<div><h3>Launching</h3><p class="muted">How long to wait between accounts.</p></div></div>
    <label class="rg"><span class="rgl">Wait between launches <b id="ldVal">18 s</b></span><input id="ldRange" type="range" min="10" max="120" step="1" value="18" aria-label="Seconds to wait between launches"></label>
    <p class="muted gempty">Shorter waits make Roblox's bot check pop up more often.</p>`);
  const su = card(`<div class="sch">${icon('<path d="M12 3v8M7 6.5a7.5 7.5 0 1 0 10 0"/>')}<div><h3>Start-up</h3><p class="muted">When the app opens and closes.</p></div></div>
    ${sw('suWin', 'Start with Windows')}${sw('suMin', 'Start hidden in the tray', 'Only when Windows starts the app')}${sw('suTray', 'Closing the window keeps the app in the tray')}
    <p class="muted gempty">Quit from the tray icon to close Roblox too.</p>`);
  const bg = card(`<div class="sch">${icon('<rect x="3" y="5" width="13" height="10" rx="2"/><path d="M8 19h13V9"/>')}<div><h3>Background windows</h3><p class="muted">Keep the PC smooth with many clients.</p></div></div>
    ${sw('bgQuiet', "Mute and slow down Roblox windows you're not using")}
    <p class="muted gempty">The window you click becomes normal again. Uses Windows volume and priority, no game changes.</p>`);
  const range = lc.querySelector('#ldRange'), ldVal = lc.querySelector('#ldVal');
  const FIELDS = { suWin: 'start_with_windows', suMin: 'start_minimized', suTray: 'close_to_tray', bgQuiet: 'quiet_background' };
  const showDelay = () => { ldVal.textContent = range.value + ' s'; range.style.setProperty('--p', ((range.value - 10) / 110 * 100) + '%'); };
  range.oninput = showDelay;

  let q = Promise.resolve();
  function save(patch) { // fresh settings, change only our fields
    q = q.then(async () => {
      try { settings = await invoke('save_settings', { settings: { ...(await invoke('get_settings')), ...patch } }); }
      catch (e) { toast(String(e), 'error'); pull(); }
    });
  }
  range.onchange = () => save({ launch_delay_secs: Number(range.value) });
  Object.entries(FIELDS).forEach(([id, key]) => { const c = (su.querySelector('#' + id) || bg.querySelector('#' + id)); c.onchange = () => save({ [key]: c.checked }); });
  async function pull() {
    try {
      const s = await invoke('get_settings');
      range.value = s.launch_delay_secs || 18; showDelay();
      Object.entries(FIELDS).forEach(([id, key]) => { [su, bg].forEach((c) => { const n = c.querySelector('#' + id); if (n) n.checked = !!s[key]; }); });
    } catch {}
  }
  showDelay();
  document.querySelector('#pgSet .scols').append(lc, su, bg);
  pull();
  new MutationObserver(() => { if (!$('app').hidden) pull(); }).observe($('app'), { attributes: true, attributeFilter: ['hidden'] });

  // ---------- 3. password strength ----------
  const COMMON = new Set(('password passw0rd password1 password12 password123 12345678 123456789 1234567890 123123123 11111111 00000000 87654321 qwertyui qwerty123 qwertyuiop 1q2w3e4r 1qaz2wsx abc12345 abcd1234 iloveyou iloveyou1 admin123 administrator letmein1 welcome1 welcome123 monkey123 dragon123 football1 baseball1 superman1 trustno1 sunshine1 princess1 master123 shadow123 michael1 jordan23 starwars1 roblox123 robloxpassword minecraft1 freefire1 fortnite1 pass1234 changeme asdfghjk asdf1234 zxcvbnm1 passpass').split(' '));
  function rate(p) {
    const l = p.toLowerCase(), base = l.replace(/[\d!@#$%^&*._-]+$/, '');
    const r = { len8: p.length >= 8, len12: p.length >= 12, mix: /[a-z]/i.test(p) && /[^a-z]/i.test(p), rare: p.length > 0 && !COMMON.has(l) && !COMMON.has(base) };
    r.lvl = !p ? -1 : !r.len8 || !r.rare ? 0 : Math.min(2, (r.len12 ? 1 : 0) + (r.mix ? 1 : 0));
    return r;
  }
  const NAMES = ['Weak', 'OK', 'Strong'];
  // input = the new-password field, after = element the meter goes below, on = extra visibility test
  function meter(input, after, on) {
    const m = el('div', 'pwm'); m.hidden = true;
    m.innerHTML = '<div class="pwb"><i></i><i></i><i></i><span class="pwl"></span></div><ul class="pwr"><li data-k="len8">At least 8 characters</li><li data-k="len12">12 or more is better</li><li data-k="mix">Mixes letters with numbers or symbols</li><li data-k="rare">Not a common password</li></ul><p class="pww" role="status"></p>';
    after.after(m);
    const s = { ack: '', m, input };
    s.upd = () => {
      const r = rate(input.value), vis = on() && input.value !== '';
      m.hidden = !vis; if (!vis) return;
      m.dataset.lvl = r.lvl;
      m.querySelectorAll('.pwb i').forEach((b, i) => b.classList.toggle('on', i <= r.lvl));
      m.querySelector('.pwl').textContent = NAMES[r.lvl];
      m.querySelectorAll('li').forEach((li) => li.classList.toggle('ok', r[li.dataset.k]));
      if (s.ack !== input.value) m.querySelector('.pww').textContent = '';
    };
    input.addEventListener('input', s.upd);
    return s;
  }
  // weak (but >= 8 and both fields match) needs a second press; shorter/mismatch falls through to app.js errors
  function gate(form, ms, second, on) {
    form.addEventListener('submit', (e) => {
      const v = ms.input.value;
      if (!on() || v.length < 8 || second.value !== v || rate(v).lvl !== 0 || ms.ack === v) return;
      e.preventDefault(); e.stopImmediatePropagation();
      ms.ack = v;
      ms.m.querySelector('.pww').textContent = 'This password is weak. Press again to use it anyway.';
    }, true);
  }
  const setup = () => !$('pw2').hidden, always = () => true;
  const m1 = meter($('pw'), $('pw2'), setup), m2 = meter($('pwNew'), $('pwNew2'), always);
  new MutationObserver(m1.upd).observe($('pw2'), { attributes: true, attributeFilter: ['hidden'] });
  gate($('lockForm'), m1, $('pw2'), setup);
  gate($('pwForm'), m2, $('pwNew2'), always);
})();

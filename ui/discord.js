'use strict';
// Discord alerts card on the Settings page. The webhook itself is never fetched or shown.
(() => {
  const invoke = window.__TAURI__.core.invoke;
  const el = (tag, cls, txt) => { const n = document.createElement(tag); if (cls) n.className = cls; if (txt != null) n.textContent = txt; return n; };
  const EVENTS = [['drop', 'Rare drops (with screenshot)'], ['gave_up', 'Auto-rejoin gave up'], ['login_expired', 'Login expired'], ['rejoin', 'Rejoined'], ['ended', 'Session ended']];

  const c = el('div', 'glass sc dc');
  c.innerHTML = '<div class="sch"><i class="si" aria-hidden="true"><svg viewBox="0 0 24 24"><path d="M4 5h16v11H9l-5 4z"/></svg></i><div><h3>Discord alerts</h3><p class="muted">Get a message when something happens.</p></div></div>';
  const stat = el('p', 'dcs'); stat.setAttribute('role', 'status');
  const row = el('div', 'dcr');
  const inp = el('input'); inp.type = 'password'; inp.autocomplete = 'off'; inp.spellcheck = false;
  inp.placeholder = 'https://discord.com/api/webhooks/…'; inp.setAttribute('aria-label', 'Discord webhook URL');
  const save = el('button', 'btn primary', 'Save'), test = el('button', 'btn', 'Send test'), rm = el('button', 'btn', 'Remove');
  save.type = test.type = rm.type = 'button';
  row.append(inp, save);
  const acts = el('div', 'dcr'); acts.append(test, rm);
  const sws = EVENTS.map(([k, label]) => {
    const l = el('label', 'sw'), i = el('input'), n = el('i', 'knob');
    i.type = 'checkbox'; i.dataset.ev = k;
    l.append(i, n, el('span', '', label));
    return l;
  });
  const lead = el('p', 'muted gempty', 'Send these');
  c.append(stat, row, acts, lead, ...sws, el('p', 'muted gempty', 'Anyone with the webhook link can post to that channel. It is stored only on this PC and is never exported.'));

  const doRun = (btn, msg, fn) => (typeof run === 'function' ? run(btn, msg, fn) : fn());

  function paint(cfg) {
    const set = !!cfg.discord_set;
    stat.textContent = set ? 'Webhook set' : 'No webhook set';
    stat.className = 'dcs ' + (set ? 'ok' : 'muted');
    test.hidden = rm.hidden = !set;
    const ev = cfg.discord_events || [];
    sws.forEach((l) => { const i = l.querySelector('input'); i.checked = ev.includes(i.dataset.ev); });
  }
  async function refresh() { try { paint(await invoke('get_drop_config')); } catch {} }

  save.onclick = () => {
    const url = inp.value.trim();
    if (!url) { inp.focus(); return; }
    doRun(save, 'Saving…', async () => {
      paint(await invoke('set_discord_webhook', { url }));
      inp.value = ''; toast('Discord webhook saved.', 'ok');
    });
  };
  inp.onkeydown = (e) => { if (e.key === 'Enter') save.onclick(); };
  rm.onclick = () => doRun(rm, 'Removing…', async () => {
    paint(await invoke('set_discord_webhook', { url: '' })); toast('Discord webhook removed.', 'ok');
  });
  test.onclick = () => doRun(test, 'Sending…', async () => { await invoke('test_discord'); toast('Test message sent.', 'ok'); });

  let q = Promise.resolve(); // one save at a time, so quick clicks don't undo each other
  sws.forEach((l) => {
    const i = l.querySelector('input');
    i.onchange = () => {
      const want = i.checked; // captured now: paint() may reset the switch before the queued save runs
      const edit = (cfg) => {
        const s = new Set(cfg.discord_events || []);
        want ? s.add(i.dataset.ev) : s.delete(i.dataset.ev);
        cfg.discord_events = [...s];
      };
      q = q.then(async () => {
        try {
          if (window.Drops) { // same queue as games.js saves, so the two can't overwrite each other
            const c = await Drops.save(edit);
            if (c) paint(c); else i.checked = !want; // save() already showed the error
          } else {
            const cfg = await invoke('get_drop_config');
            edit(cfg);
            paint(await invoke('save_drop_config', { config: cfg }));
          }
        } catch (e) { i.checked = !want; toast(String(e), 'error'); }
      });
    };
  });

  window.Drops?.on((r) => { if (r === 'reset') paint({}); }); // no stale "Webhook set" after lock/reset
  document.querySelector('#pgSet .scols').append(c);
  refresh();
  const base = showPage;
  showPage = (p) => { base(p); if (p === 'set') refresh(); };
})();

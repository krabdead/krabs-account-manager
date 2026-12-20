'use strict';
// Themes + backup. Standalone: reads app.js globals (toast, run, render, applySettings, accounts, settings) only at event time.
(() => {
  const invoke = window.__TAURI__.core.invoke;
  const THEMES = [['obsidian', 'Obsidian', 262], ['crimson', 'Crimson', 346], ['ocean', 'Ocean', 205], ['emerald', 'Emerald', 152], ['gold', 'Gold', 40]];
  const KEY = 'krabs-theme'; // cached so the lock screen is themed before the vault (and settings) can be read
  let cur = { theme: 'obsidian', darker: false };

  function apply(theme, darker) {
    cur = { theme: THEMES.some((t) => t[0] === theme) ? theme : 'obsidian', darker: !!darker };
    document.body.dataset.theme = cur.theme;
    document.body.toggleAttribute('data-darker', cur.darker);
    try { localStorage.setItem(KEY, JSON.stringify(cur)); } catch {}
    document.querySelectorAll('.tsb').forEach((b) => { const on = b.dataset.t === cur.theme; b.setAttribute('aria-checked', on); b.tabIndex = on ? 0 : -1; });
    const d = document.getElementById('darkSw'); if (d) d.checked = cur.darker;
  }
  try { const c = JSON.parse(localStorage.getItem(KEY)); apply(c.theme, c.darker); } catch { apply('obsidian', false); }

  async function pull() { // adopt the saved settings (needs an unlocked vault)
    try { const s = await invoke('get_settings'); apply(s.theme, s.darker); } catch {}
  }
  pull();
  new MutationObserver(() => { if (!document.getElementById('app').hidden) pull(); }).observe(document.getElementById('app'), { attributes: true, attributeFilter: ['hidden'] });

  let q = Promise.resolve(); // serialise saves so quick clicks cannot reorder
  function save(theme, darker) {
    apply(theme, darker);
    q = q.then(async () => {
      try {
        const s = await invoke('save_settings', { settings: { ...(await invoke('get_settings')), theme: cur.theme === 'obsidian' ? '' : cur.theme, darker: cur.darker } });
        settings = s; // app.js cache
      } catch (e) { toast(String(e), 'error'); }
    });
  }

  // ---- cards ----
  const icon = (d) => `<i class="si" aria-hidden="true"><svg viewBox="0 0 24 24">${d}</svg></i>`;
  function card(html) { const c = document.createElement('div'); c.className = 'glass sc'; c.innerHTML = html; return c; }

  const ap = card(`<div class="sch">${icon('<circle cx="12" cy="12" r="8.5"/><path d="M12 3.5v17M12 3.5a8.5 8.5 0 0 1 0 17" fill="currentColor"/>')}<div><h3>Appearance</h3><p class="muted">Pick a colour theme.</p></div></div>
    <div id="tsw" class="tsw" role="radiogroup" aria-label="Theme"></div>
    <label class="sw"><input id="darkSw" type="checkbox"><i class="knob"></i><span>Darker (deeper background, less glow)</span></label>`);
  const grp = ap.querySelector('#tsw');
  THEMES.forEach(([id, name, h]) => {
    const b = document.createElement('button');
    b.type = 'button'; b.className = 'tsb'; b.dataset.t = id; b.setAttribute('role', 'radio'); b.setAttribute('aria-checked', 'false');
    b.innerHTML = `<i style="--h:${h}"></i><span>${name}</span>`;
    b.onclick = () => save(id, cur.darker);
    grp.append(b);
  });
  grp.addEventListener('keydown', (e) => {
    const d = { ArrowRight: 1, ArrowDown: 1, ArrowLeft: -1, ArrowUp: -1 }[e.key];
    if (!d) return;
    e.preventDefault();
    const i = (THEMES.findIndex((t) => t[0] === cur.theme) + d + THEMES.length) % THEMES.length;
    save(THEMES[i][0], cur.darker);
    grp.children[i].focus();
  });
  ap.querySelector('#darkSw').onchange = (e) => save(cur.theme, e.target.checked);

  const bk = card(`<div class="sch">${icon('<path d="M12 4v11M7.5 10.5L12 15l4.5-4.5M5 19h14"/>')}<div><h3>Backup</h3><p class="muted">Groups, notes, colours and settings.</p></div></div>
    <div class="bk"><button id="bkExp" class="btn primary" type="button"><span class="lbl">Export</span></button><button id="bkImp" class="btn" type="button"><span class="lbl">Import</span></button></div>
    <p class="muted gempty bknote">Logins and cookies are never in the file. After importing on another PC, add the accounts again and their groups, notes and colours come back.</p>
    <input id="bkFile" type="file" accept=".json,application/json" hidden>`);
  const file = bk.querySelector('#bkFile');
  bk.querySelector('#bkExp').onclick = async (e) => {
    const j = await run(e.currentTarget, 'Exporting…', () => invoke('export_data'));
    if (j == null) return;
    const a = document.createElement('a');
    a.href = URL.createObjectURL(new Blob([typeof j === 'string' ? j : JSON.stringify(j, null, 2)], { type: 'application/json' }));
    a.download = `krabs-backup-${new Date().toLocaleDateString('en-CA')}.json`;
    document.body.append(a); a.click(); a.remove();
    setTimeout(() => URL.revokeObjectURL(a.href), 4000);
    toast('Backup exported.', 'ok');
  };
  bk.querySelector('#bkImp').onclick = () => { file.value = ''; file.click(); };
  file.onchange = async () => {
    const f = file.files[0];
    if (!f) return;
    if (f.size > 2 * 1024 * 1024) return toast('That file is too big for a backup (max 2 MB).', 'error');
    const json = await f.text();
    const r = await run(bk.querySelector('#bkImp'), 'Importing…', () => invoke('import_data', { json }));
    if (!r) return;
    accounts = r[0]; // app.js globals
    render();
    await pull();
    try { settings = await invoke('get_settings'); applySettings(); } catch {}
    toast(`Imported: labels for ${r[1]} of ${r[2]} accounts, settings merged`, 'ok');
    try { const f2 = await invoke('apply_hotkeys'); if (f2?.length) toast('Hotkey not available: ' + f2.map((x) => x[0] + ' (' + x[1] + ')').join(', '), 'error'); } catch (e) { toast(String(e), 'error'); }
  };

  document.querySelector('#pgSet .scols').append(ap, bk);
})();

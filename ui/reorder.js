// Drag and drop (and Alt+Up/Down) reordering of the account list. Uses app.js globals: accounts, render, invoke, toast.
(() => {
  const list = document.getElementById('list');
  const idOf = (row) => Number(row.querySelector('.ed')?.dataset.ed);
  const rows = () => [...list.querySelectorAll('.acc')];
  // Only reorder the full list in saved order: a search, filter or other sort makes the DOM differ from `accounts`.
  const custom = () => {
    const ids = rows().map(idOf);
    if (window.Acc2 && !Acc2.isCustom()) return false; // Name/Group sort can match saved order by chance
    return ids.length > 1 && ids.length === accounts.length && ids.every((id, i) => id === accounts[i].user_id);
  };
  let busy = false;

  async function save(ids, focusId) {
    if (busy) return;
    busy = true;
    try {
      accounts = await invoke('reorder_accounts', { userIds: ids });
      render();
      scan(); // new rows get tabIndex now, not in the observer microtask, so focus() works
      if (focusId) list.querySelector(`.ed[data-ed="${focusId}"]`)?.closest('.acc')?.focus();
    } catch (e) { toast(String(e), 'error'); } finally { busy = false; }
  }

  function decorate(row) {
    if (row.dataset.dnd) return;
    row.dataset.dnd = '1';
    row.tabIndex = 0;
    const h = document.createElement('span');
    h.className = 'dragh';
    h.textContent = '\u22EE\u22EE';
    h.title = 'Drag to reorder (Alt+Up/Down on the focused card)';
    h.onclick = (e) => e.stopPropagation(); // row click toggles selection
    // draggable only from the handle, so checkboxes and text keep working
    h.onmousedown = () => { if (custom()) row.draggable = true; };
    row.onmouseup = () => { if (!row.classList.contains('dragging')) row.draggable = false; }; // plain click: undo
    row.prepend(h);
    row.ondragend = () => { row.draggable = false; row.classList.remove('dragging'); clearMarks(); };
    row.ondragstart = (e) => {
      if (!custom()) return e.preventDefault();
      e.dataTransfer.effectAllowed = 'move';
      e.dataTransfer.setData('text/plain', String(idOf(row)));
      row.classList.add('dragging');
    };
    row.ondragover = (e) => {
      const drag = list.querySelector('.dragging');
      if (!drag || drag === row) return;
      e.preventDefault();
      const after = e.clientY > row.getBoundingClientRect().top + row.offsetHeight / 2;
      clearMarks();
      row.classList.add(after ? 'drop-after' : 'drop-before');
    };
    row.ondrop = (e) => {
      const drag = list.querySelector('.dragging');
      if (!drag || drag === row) return;
      e.preventDefault();
      const after = row.classList.contains('drop-after');
      clearMarks();
      const ids = rows().filter((r) => r !== drag).map(idOf);
      const at = ids.indexOf(idOf(row)) + (after ? 1 : 0);
      ids.splice(at, 0, idOf(drag));
      save(ids);
    };
    row.onkeydown = (e) => {
      if (e.target !== row || !e.altKey || (e.key !== 'ArrowUp' && e.key !== 'ArrowDown') || !custom()) return;
      e.preventDefault();
      const ids = rows().map(idOf), id = idOf(row), i = ids.indexOf(id), j = i + (e.key === 'ArrowUp' ? -1 : 1);
      if (j < 0 || j >= ids.length) return;
      [ids[i], ids[j]] = [ids[j], ids[i]];
      save(ids, id);
    };
  }
  const clearMarks = () => list.querySelectorAll('.drop-before,.drop-after').forEach((r) => r.classList.remove('drop-before', 'drop-after'));

  const hint = document.createElement('p');
  hint.className = 'muted';
  hint.textContent = 'Clear search, filters and group, and pick Custom order to reorder.';
  hint.hidden = true;
  list.before(hint);
  const scan = () => {
    rows().forEach(decorate);
    const ok = custom();
    list.classList.toggle('reorderable', ok);
    hint.hidden = ok || rows().length < 1 || accounts.length < 2;
  };
  new MutationObserver(scan).observe(list, { childList: true });
  scan();
})();

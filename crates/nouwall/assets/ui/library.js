// The Library screen: the list, what can be done with a wallpaper, and import.
import { KINDS, cleanTag, find, kindOf, resLabel, tagCounts } from './logic.js';
import { $, $$, KIND_ICON, SEV_ICON, actions, activeOn, call, chip, descOf, dialog, emptyHtml, entry, esc, icon, kindName, monitorName, on, openMenu, primary, redraw, run, screens, spanned, store, t, titleOf, toast, tx, ui, warnLine } from './page.js';
import { thumbHtml } from './preview.js';
import { addToPlaylist } from './playlists.js';
import { hasEdits, openTab, renderStage, saveDraft } from './tune.js';

const SORTS = ['added', 'used', 'title', 'kind'];
const view = { text: '', kind: 'all', tags: [], favourites: false, sort: SORTS.includes(store.get('nouwall.sort')) ? store.get('nouwall.sort') : 'added' };
const textOf = e => ({ title: titleOf(e), description: descOf(e) || '' });

export function renderLibrary() {
  if (!entry(ui.selected)) ui.selected = (ui.state.monitors.find(m => m.primary && entry(m.wallpaper)) || {}).wallpaper || (ui.state.library[0] || {}).id || null;
  renderList(); renderInfo(); renderStage();
}

function facts(e) {
  const f = [kindName(kindOf(e))];
  if (e.video) { f.push(resLabel(e.video.width, e.video.height)); if (e.video.fps) f.push(e.video.fps + ' fps'); }
  if (e.shader_cost) f.push(t('lib.load', { n: e.shader_cost }));
  if (e.remote) f.push(t('lib.online'));
  return f.map(esc).join('<span class="sep">·</span>');
}
/** The worst thing there is to say about a wallpaper. */
const worst = e => (e.errors && e.errors.length ? { severity: 'critical', title: t('src.error') } : e.held ? { severity: 'critical', title: t('held') } : ['critical', 'warn', 'info'].map(s => e.warnings.find(w => w.severity === s)).find(Boolean));
const moreButton = e => `<button type="button" class="btn ghost sm icon more" data-a="more" data-id="${esc(e.id)}" aria-haspopup="menu" aria-label="${tx('lib.moreFor', { title: titleOf(e) })}" title="${tx('lib.more')}">${icon('more', 'dots')}</button>`;

function renderList() {
  const lib = ui.state.library, tags = tagCounts(lib);
  view.tags = view.tags.filter(x => tags.some(([name]) => name === x));
  const kinds = KINDS.filter(k => k === view.kind || lib.some(e => kindOf(e) === k));
  redraw($('#filterSeg'), [['all', t('filter.all')], ...kinds.map(k => [k, kindName(k)])].map(([k, x]) => `<button type="button" data-a="kind" data-v="${k}" aria-pressed="${view.kind === k}">${esc(x)}</button>`).join(''));
  $('#sort').innerHTML = SORTS.map(k => `<option value="${k}"${k === view.sort ? ' selected' : ''}>${tx('sort.' + k)}</option>`).join('');
  $('#favOnly').setAttribute('aria-pressed', String(view.favourites));
  $('#tagBtn').hidden = !tags.length;
  $('#tagline').hidden = !view.tags.length;
  redraw($('#tagline'), view.tags.map(x => `<span class="chip accent">${icon('tag')}${esc(x)}<button type="button" data-a="tagOff" data-v="${esc(x)}" aria-label="${tx('tags.off', { tag: x })}">${icon('x')}</button></span>`).join(''));
  const shown = find(lib, view, textOf);
  $('#shown').textContent = shown.length === lib.length ? '' : t('lib.shown', { n: shown.length, all: lib.length });
  redraw($('#library'), shown.map(e => {
    const w = worst(e), on = e.id === ui.selected;
    return `<div class="item${on ? ' sel' : ''}" role="listitem" data-id="${esc(e.id)}"><button type="button" class="item-main" data-a="pick" data-id="${esc(e.id)}"${on ? ' aria-current="true"' : ''}>${thumbHtml(e, activeOn(e.id).length > 0)}<div class="meta"><div class="nm"><span class="name" title="${esc(titleOf(e))}">${esc(titleOf(e))}</span>${e.favourite ? icon('star', 'star') : ''}</div><div class="facts">${icon(KIND_ICON[kindOf(e)])}${facts(e)}${w ? `<span class="sep">·</span><span class="w-${w.severity}" title="${esc(w.title)}">${icon(SEV_ICON[w.severity])}</span>` : ''}</div><div class="tags">${esc(e.tags.join(', '))}</div></div></button>${moreButton(e)}</div>`;
  }).join('') || (lib.length ? emptyHtml('search', '', t('lib.noMatch'), `<button type="button" class="btn sm" data-a="clearFilter">${tx('lib.clear')}</button>`) : emptyHtml('layers', '', t('lib.none'))));
}

export function renderInfo() {
  const e = entry(ui.selected), box = $('#stageInfo');
  if (!e) { box.innerHTML = ''; return; }
  const active = activeOn(e.id).map(monitorName), chips = [], kind = kindOf(e);
  if (active.length) chips.push(chip(t('lib.activeOn', { list: active.join(', ') }), 'check', 'ok'));
  chips.push(chip(kindName(kind), KIND_ICON[kind]));
  if (e.video) {
    chips.push(chip(`${e.video.width}×${e.video.height}`));
    if (e.video.fps) chips.push(chip(e.video.fps + ' fps'));
    if (e.video.codec) chips.push(chip(e.video.codec.toUpperCase()));
  }
  if (e.shader_cost) chips.push(chip(t('lib.load', { n: e.shader_cost })));
  if (e.remote) chips.push(chip(t('lib.online'), 'globe'));
  e.tags.forEach(x => chips.push(chip(x, 'tag')));
  const first = (e.errors || [])[0];
  const error = first ? warnLine('critical', first.line ? t('src.errorAt', { file: e.entry, line: first.line, msg: first.message }) : first.message, t('src.error.sub'), `<button type="button" class="btn sm" data-a="showSource">${tx('src.show')}</button>`) : '';
  const held = e.held ? warnLine('critical', t('held'), t('held.sub'), `<button type="button" class="btn sm" data-a="tryAgain">${tx('held.again')}</button>`) : '';
  const desc = descOf(e) || (e.author ? t('lib.by', { name: e.author }) : '');
  redraw(box, `<div class="stage-title"><div class="t"><h2>${esc(titleOf(e))}</h2>${desc ? `<p>${esc(desc)}</p>` : ''}</div>
    <button type="button" class="btn ghost sm icon" data-a="fav" aria-pressed="${!!e.favourite}" aria-label="${tx('lib.fav')}" title="${tx('lib.fav')}">${icon('star')}</button>${moreButton(e)}</div>
    <div class="badges">${chips.join('')}</div>${held}${error}${warnings(e.warnings)}`);
}
const warnings = list => list.map(w => warnLine(w.severity, w.title, w.message)).join('');

export function select(id) {
  if (id !== ui.selected) { ui.selected = id; store.set('nouwall.sel', id); }
  renderLibrary();
}

// ---------- apply ----------
export async function apply(id, monitor, force = false) {
  if (id === ui.selected && hasEdits() && !(await saveDraft())) return;
  try {
    const r = await call('apply', { id, monitor: spanned() ? primary().index : monitor === 'all' || monitor === '' || monitor == null ? 'all' : Number(monitor), force });
    if (!r.applied) return askApply(id, monitor, r.warnings);
    toast(t('toast.applied', { title: titleOf(entry(id)) || id }));
  } catch (err) { toast(err.message, true); }
}
/** The safe choice has the focus, so a stray Enter does no harm. */
function askApply(id, monitor, list) {
  const crit = list.some(w => w.severity === 'critical');
  const d = dialog({
    ic: 'alert', color: crit ? 'crit' : 'warn', title: t(crit ? 'confirm.crit' : 'confirm.warn'),
    lead: t('confirm.lead', { title: titleOf(entry(id)) || id, tier: ui.state.tier.tier.toUpperCase() }),
    body: `<div class="stack">${warnings(list)}</div>`, ok: t('dlg.useAnyway'), onOk() { apply(id, monitor, true); },
  });
  $('[data-x]', d).focus();
}
on('confirm', p => askApply(p.id, p.monitor, p.warnings));

// ---------- one wallpaper ----------
function wallpaperMenu(at, id) {
  const e = entry(id), ms = screens(), shown = activeOn(id).length > 0;
  if (!e) return;
  openMenu(at, [
    ['check', t('lib.apply'), () => apply(id, 'all'), ms.length > 1 ? { small: t('menu.onAll') } : {}],
    ...(ms.length > 1 ? [['monitor', t('menu.onOne'), () => openMenu(at, ms.map(m => ['monitor', monitorName(m), () => apply(id, m.index), { end: `${m.width}×${m.height}` }]), t('menu.which'))]] : []),
    ['playlist', t('menu.playlist'), () => addToPlaylist(e)],
    ['image', t('menu.still'), () => useAsWindows(e), { small: t(shown ? 'menu.still.sub' : 'menu.still.off'), off: !shown }],
    null,
    ['star', t(e.favourite ? 'menu.unfav' : 'menu.fav'), () => favourite(e)],
    ['tag', t('menu.tags'), () => editTags(e)],
    ...(e.kind === 'shader' ? [['code', t('menu.source'), () => { select(id); openTab('source'); $('#content').scrollTop = 0; }]] : []),
    null,
    ['export', t('menu.export'), () => exportOne(e), { small: t('menu.export.sub') }],
    ['trash', t('lib.delete'), () => askRemove(e), { danger: true }],
  ], titleOf(e));
}
/** The picture on the screen, for the time while nouwall is closed. */
async function useAsWindows(e) {
  try {
    const got = await call('still_of', { id: e.id });
    const list = spanned() ? [monitorName(primary())] : ui.state.monitors.filter(m => got.includes(m.index)).map(monitorName);
    toast(t('toast.still', { title: titleOf(e), list: list.join(', ') }));
  } catch (err) { toast(err.message, true); }
}
const favourite = e => run('favourite', { id: e.id, on: !e.favourite });

function askRemove(e) {
  const d = dialog({
    ic: 'trash', color: 'crit', title: t('del.title'), lead: t('del.lead', { title: titleOf(e) }), ok: t('del.ok'),
    async onOk() { await call('remove', { id: e.id }); toast(t('toast.removed')); },
  });
  $('[data-x]', d).focus();
}

function editTags(e) {
  let tags = [...e.tags];
  const add = input => { for (const x of input.value.split(',').map(cleanTag)) if (x && !tags.includes(x)) tags.push(x); input.value = ''; };
  dialog({
    ic: 'tag', title: t('tags.title', { title: titleOf(e) }), ok: t('lib.save'),
    body: `<div class="tag-edit" id="tagBox"></div><div class="field"><label for="tagIn">${tx('tags.add')}</label><input type="text" id="tagIn" list="tagAll" maxlength="60" placeholder="${tx('tags.hint')}" autofocus><datalist id="tagAll">${tagCounts(ui.state.library).map(([x]) => `<option value="${esc(x)}">`).join('')}</datalist></div>`,
    setup(d) {
      const box = $('#tagBox', d), input = $('#tagIn', d);
      const draw = () => { box.innerHTML = tags.map((x, n) => `<span class="chip">${esc(x)}<button type="button" data-n="${n}" aria-label="${tx('tags.remove', { tag: x })}">${icon('x')}</button></span>`).join('') || `<span class="muted">${tx('tags.none')}</span>`; };
      draw();
      box.onclick = ev => { const b = ev.target.closest('button'); if (b) { tags.splice(+b.dataset.n, 1); draw(); input.focus(); } };
      input.onkeydown = ev => { if (ev.key === 'Enter' && input.value.trim()) { ev.preventDefault(); add(input); draw(); } };
    },
    async onOk(d) { add($('#tagIn', d)); await call('tags', { id: e.id, tags }); },
  });
}

let exporting = '';
async function exportOne(e) {
  exporting = titleOf(e);
  try { const path = await call('export', { id: e.id }); if (path) toast(t('toast.exported', { path })); } catch (err) { toast(err.message, true); }
  exporting = '';
}

// ---------- import ----------
let job = null;       // {name, done, total} of the running import or export
let results = [];     // what became of dropped files
function renderImport() {
  const p = $('#impPanel');
  p.hidden = !job && !results.length;
  if (p.hidden) { p.innerHTML = ''; return; }
  const part = job && job.total ? Math.min(100, Math.round(job.done / job.total * 100)) : null;
  const row = (ic, cls, name, note) => `<div class="imp-row">${icon(ic, 'i ' + cls)}<div><b title="${esc(name)}">${esc(name)}</b>${note}</div></div>`;
  const running = job && row(exporting ? 'export' : 'import', '', job.name, `<div class="bar${part === null ? ' busy' : ''}" role="progressbar" aria-valuemin="0" aria-valuemax="100"${part === null ? '' : ` aria-valuenow="${part}"`} aria-label="${esc(job.name)}"><i style="width:${part ?? 30}%"></i></div><small>${part === null ? tx('imp.working') : part + '%'}</small>`);
  redraw(p, `<div class="panel-h"><h2>${tx(job ? (exporting ? 'imp.exporting' : 'imp.adding') : 'imp.finished')}</h2><button type="button" class="btn ghost sm" data-a="${job ? 'impCancel' : 'impClose'}">${tx(job ? 'dlg.cancel' : 'dlg.close')}</button></div>
    <div class="imp">${running || ''}${results.map(r => (r.error ? row('octagon', 'err-i', r.name, r.error === r.name ? '' : `<small>${esc(r.error)}</small>`) : row('check', 'ok-i', r.name, `<small>${esc(r.note)}</small>`))).join('')}</div>`);
}
function added(r) {
  if (!r) return '';
  ui.selected = r.id; store.set('nouwall.sel', r.id);
  if (ui.state && entry(r.id)) renderLibrary();
  return r.warnings && r.warnings[0] ? r.warnings[0].title : '';
}
on('progress', p => { job = p; renderImport(); });
on('imported', r => { const note = added(r); results.push({ name: r.title, note: note || t('imp.added') }); renderImport(); });
on('failed', message => {
  // "file name: what went wrong"
  const cut = message.indexOf(': ');
  results.push({ name: cut > 0 ? message.slice(0, cut) : message, error: cut > 0 ? message.slice(cut + 2) : message });
  renderImport();
  if (ui.tab !== 'library') toast(message, true);
});
on('drag', over => {
  const was = !$('#drop').hidden;
  $('#drop').hidden = !over;
  if (!over || was) return;
  // Files are dropped on the window as a whole; the results are shown in the library.
  if (!job) results = [];
  renderImport();
  if (ui.tab !== 'library') actions.tab({ dataset: { tab: 'library' } });
});

async function importWith(cmd, args) {
  try {
    const r = await call(cmd, args);
    if (!r) return;
    const note = added(r);
    toast(note ? t('toast.importedWarn', { title: r.title, warn: note }) : t('toast.imported', { title: r.title }));
  } catch (err) { toast(err.message, true); }
}
function askAddress() {
  dialog({
    ic: 'globe', title: t('url.title'), lead: t('url.lead'), ok: t('url.add'),
    body: `<div class="field"><label for="urlInput">${tx('url.address')}</label><input type="url" id="urlInput" placeholder="https://" spellcheck="false" autofocus></div><div class="field"><label for="urlName">${tx('url.name')}</label><input type="text" id="urlName" placeholder="${tx('url.optional')}"></div>`,
    async onOk(d) {
      const r = await call('import_url', { url: $('#urlInput', d).value.trim(), title: $('#urlName', d).value });
      added(r);
      toast(t('toast.imported', { title: r.title }));
    },
  });
}

Object.assign(actions, {
  pick(b) { select(b.dataset.id); },
  more(b) { wallpaperMenu(b, b.dataset.id); },
  fav() { favourite(entry(ui.selected)); },
  showSource() { openTab('source'); },
  async tryAgain() {
    try { const problem = await call('try_again', { id: ui.selected }); if (problem) toast(problem, true); } catch (err) { toast(err.message, true); }
  },
  kind(b) { view.kind = b.dataset.v; renderList(); },
  favOnly() { view.favourites = !view.favourites; renderList(); },
  tagOff(b) { view.tags = view.tags.filter(x => x !== b.dataset.v); renderList(); $('#tagBtn').focus(); },
  clearFilter() { Object.assign(view, { text: '', kind: 'all', tags: [], favourites: false }); $('#search').value = ''; renderList(); $('#search').focus(); },
  tags(b) {
    openMenu(b, tagCounts(ui.state.library).slice(0, 40).map(([x, n]) => ['tag', x, () => { view.tags = view.tags.includes(x) ? view.tags.filter(y => y !== x) : [...view.tags, x]; renderList(); }, { end: String(n), checked: () => view.tags.includes(x), stay: true }]), t('tags.filter'));
  },
  importMenu(b) {
    openMenu(b, [
      ['file', t('imp.file'), () => importWith('import'), { small: t('imp.file.sub') }],
      ['images', t('imp.slides'), () => importWith('slideshow_folder', { slideshow: { folder: '' } }), { small: t('imp.slides.sub') }],
      ['folder', t('imp.folder'), () => importWith('import_folder'), { small: t('imp.folder.sub') }],
      ['link', t('imp.url'), askAddress, { small: t('imp.url.sub') }],
    ], t('imp.button'));
  },
  impClose() { results = []; renderImport(); },
  impCancel() { run('cancel'); },
  apply() { apply(ui.selected, $('#targetSel').value); },
});
$('#search').addEventListener('input', ev => { view.text = ev.target.value; renderList(); });
$('#sort').addEventListener('change', ev => { view.sort = ev.target.value; store.set('nouwall.sort', view.sort); renderList(); });
$('#library').addEventListener('dblclick', ev => { if (ev.target.closest('.item-main')) actions.apply(); });
$('#library').addEventListener('contextmenu', ev => {
  const it = ev.target.closest('.item');
  if (!it) return;
  ev.preventDefault();
  // The menu key has no pointer position: open it at the row.
  const back = $('.more', it);
  wallpaperMenu(ev.clientX || ev.clientY ? { x: ev.clientX, y: ev.clientY, back } : back, it.dataset.id);
});
$('#library').addEventListener('keydown', ev => {
  const b = ev.target.closest('.item-main'), all = $$('.item-main', ev.currentTarget), i = all.indexOf(b);
  const to = { ArrowDown: i + 1, ArrowUp: i - 1, Home: 0, End: all.length - 1 }[ev.key];
  if (i < 0 || to === undefined) return;
  ev.preventDefault();
  if (all[to]) all[to].focus();
});

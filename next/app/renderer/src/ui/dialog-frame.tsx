import { useEffect, useRef, useState } from 'react';
import { NamedLocations } from '../features/projectassets/NamedLocations';
import { AiSettings } from '../ai/Settings';
import { tr } from '../i18n';
import type { EditResult } from '../engine';
import { documentPath } from '../project';
import { DialogFields } from './dialog/DialogFields';
import { focusDialog, handleDialogKey } from './dialog/keyboard';
import type { Definition, Field, Preview, Row, State, Units, Value } from './dialog/schema';
import { PREVIEW_PANELS, STATUS_PANELS } from './dialog-editors';

/** An SVG string that is safe to put into the page: the engine's answer, and nothing that runs. */
const safeSvg = (svg: string | undefined) => svg && svg.trimStart().startsWith('<svg') && !/<script|\son[a-z]+\s*=|javascript:/i.test(svg) ? svg : null;

/** A value set at a field path (`name`, `name/row/sub`), as the engine sets it. */
function setAt(values: Record<string, Value>, path: string, value: Value): Record<string, Value> {
  const [name, row, sub] = path.split('/');
  if (row === undefined) return { ...values, [name]: value };
  const rows = [...(values[name] as Row[])], i = Number(row);
  rows[i] = sub === undefined ? value as unknown as Row : { ...rows[i], [sub]: value as number | boolean | string };
  return { ...values, [name]: rows };
}

/** One form renderer; fields, tabs, buttons and the edit commands belong to the shared registry (next/shared/dialogs/<id>.json).
 *  With `scope="app"` it shows the engine's app dialog (no document needed); `done` gets what the applied dialog's requests answered. */
export function DialogFrame({ path = '', projectRoot, units, applied, scope = 'document', done }: {
  path?: string; projectRoot?: string; units: Units; applied?: (edit: EditResult) => void; scope?: 'app' | 'document'; done?: (dialog: string, result: unknown) => void | Promise<unknown>;
}) {
  const [state, setState] = useState<State>(null), [definitions, setDefinitions] = useState<Record<string, Definition>>({});
  const [error, setError] = useState(''), [busy, setBusy] = useState(false), [tab, setTab] = useState('');
  // the button whose requests are on their way (a status panel says a print is being sent)
  const [running, setRunning] = useState('');
  // what a dialog that stays open says once a button has applied (until a value changes or it closes)
  const [notice, setNotice] = useState<{ dialog: string; text: string } | null>(null);
  const callback = useRef(applied); callback.current = applied;
  const finished = useRef(done); finished.current = done;
  const pending = useRef(Promise.resolve());
  const aiFieldErrors = useRef(new Map<string,string>());
  const inflight = useRef(0);
  const known = useRef(definitions); known.current = definitions;
  const current = useRef<State>(null); current.current = state;
  const box = useRef<HTMLDivElement>(null);
  // the first box is ready to type in, as the dialogs of the screen always were; a dialog opens on its first tab
  useEffect(() => {
    aiFieldErrors.current.clear();
    setTab(current.current?.context.tab ?? '');
    return focusDialog(box.current);
  }, [state?.dialog]);
  useEffect(() => {
    let gone = false;
    setState(null);
    const off = window.folio.onEvent(event => {
      // the app dialog's events say so (`scope`), a document dialog's name the document
      const ours = scope === 'app' ? (event as { scope?: string }).scope === 'app' : (event as { scope?: string }).scope !== 'app' && event.path === path;
      if (event.event !== 'dialog-state' || !ours) return;
      const detail = event.detail as { dialogState: State; edit: EditResult | null; dialog?: string; result?: unknown; progress?: boolean };
      // (a long request's progress, kept in the dialog's values by the engine: shown while that request is still out)
      if (detail.progress) { setState(detail.dialogState); return; }
      // an echo of what this screen just sent is replaced by the engine's answer when the last request is through;
      // a closing (applied or cancelled) always shows at once
      if (detail.edit) callback.current?.(detail.edit);
      // what an applied dialog made is taken in first (the settings read again), then it closes
      const taking = detail.result != null && detail.dialog ? finished.current?.(detail.dialog, detail.result) : undefined;
      const show = () => { if (!inflight.current || detail.dialogState === null) { setState(detail.dialogState); setError(''); } };
      if (taking instanceof Promise) void taking.catch(() => undefined).finally(show); else show();
    });
    void window.folio.request({ cmd: 'dialogState', scope }).then(({ header }) => {
      if (!gone && header.ok) { setDefinitions(header.dialogs as Record<string, Definition>); setState(header.dialogState as State); }
    });
    return () => { gone = true; off(); };
  }, [path, scope]);
  const explain = (header: Record<string, unknown>) => {
    const dialog = current.current && known.current[current.current.dialog];
    const [name, , sub] = String(header.field ?? '').split('/');
    const top = dialog?.fields.find(x => x.name === name), f = sub ? top?.fields?.find(x => x.name === sub) : top;
    if (f && header.reason === 'outOfRange' && f.rangeMessage) return tr(f.rangeMessage);
    const said = f?.messages?.[String(header.reason)] ?? top?.messages?.[String(header.reason)];
    if (said) return tr(said);
    if (f) return tr('올바른 값을 넣으세요: {name}', { name: tr(f.label ?? f.name) });
    const meant = header.errorKind === 'appCommand' && dialog?.errors?.[String(header.error).split(': ')[0]];
    if (meant) return tr(meant, { 0: String(header.error).split(': ').slice(1).join(': ') });
    // a document request a button sent was refused (a print): what its kind means, then the engine's own words
    const kind = header.errorKind === 'dialogRequest' && dialog?.errors?.[String(header.code ?? '')];
    if (kind) return tr(kind, { 0: String(header.error ?? '') });
    return String(header.error);
  };
  const send = (cmd: string, args: Record<string, unknown> = {}) => {
    const field = current.current?.dialog==='aiSettings' && cmd==='setDialogField' ? String(args.field) : null;
    inflight.current++;
    const task = pending.current.then(async () => {
      try {
        const { header } = await window.folio.request({ cmd, scope, ...args });
        if (!header.ok) throw new Error(explain(header));
        if(field) aiFieldErrors.current.delete(field);
        return header;
      } finally { inflight.current--; }
    // (an applied dialog with a result is closed by its event, once the result is taken in; one a button keeps open (Save Preset) shows
    // the values its answer has)
    }).then(header => { if (!inflight.current && header.dialogState !== undefined && (header.result === undefined || header.dialogState !== null)) { setState(header.dialogState as State); setError(''); } });
    pending.current = task.catch(e => {
      const message=String(e.message ?? e);
      if(field) aiFieldErrors.current.set(field,message);
      setError(message);
    });
    return pending.current;
  };
  // a preview follows the values a moment after the last change; an answer that is no longer the newest question is dropped
  const [preview, setPreview] = useState<Preview | null>(null), [previewing, setPreviewing] = useState(false);
  const asked = useRef(0);
  // (a dialog in stages asks only while it shows its form: File ▸ Package's plan is not asked for again while it runs)
  const stagesOf = state ? definitions[state.dialog]?.stages : undefined;
  const wantsPreview = !!(state && definitions[state.dialog]?.preview) && (!stagesOf || state?.values[stagesOf.field] === stagesOf.form);
  const previewValues = state?.dialog === 'newIssue' ? state.values.source : state?.values;
  const previewKey = wantsPreview ? JSON.stringify(previewValues) : '';
  useEffect(() => {
    if (!wantsPreview) { setPreview(null); setPreviewing(false); return; }
    const mine = ++asked.current;
    setPreviewing(true);
    const timer = window.setTimeout(() => {
      void pending.current.then(() => window.folio.request({ cmd: 'dialogPreview', scope })).then(({ header }) => {
        if (asked.current !== mine) return;
        setPreview(header.ok ? header.preview as Preview : { ok: false, error: String(header.error ?? '') });
        setPreviewing(false);
      }, () => { if (asked.current === mine) { setPreview({ ok: false }); setPreviewing(false); } });
    }, 200);
    return () => window.clearTimeout(timer);
  }, [wantsPreview, previewKey, state?.dialog]);
  if (!state || !definitions[state.dialog]) return null;
  const def = definitions[state.dialog];
  const change = (field: string, value: Value) => {
    setNotice(null);
    setState(s => s && { ...s, values: setAt(s.values, field, value), drafts: { ...s.drafts, [field]: null } });
    void send('setDialogField', { field, value });
  };
  const draft = (field: string, text: string | null) => {
    setState(s => s && { ...s, drafts: { ...s.drafts, [field]: text } });
    void send('setDialogField', { field, draft: text });
  };
  // rows are added, removed and moved by the engine; the screen shows its answer
  const rowOp = (f: Field, row: 'add' | 'remove' | 'move', at?: number, to?: number) =>
    void send('setDialogField', { field: at === undefined ? f.name : `${f.name}/${at}`, row, ...(to === undefined ? {} : { to }), ...(row === 'add' && f.newRow ? { value: f.newRow } : {}) });
  const close = () => { setNotice(null); void send('cancelDialog'); };
  const run = async (action: string) => {
    if (busy) return;
    // a file the button writes is chosen in the system's save window first (the engine checks the path it is given); no file, nothing done
    for (const f of def.fields.filter(x => (x.saveAs || x.openAs) && def.needs?.[action]?.includes(x.name))) {
      // (the name it starts from may be the document's: `{fileName}`; a file to read comes from the system's open window)
      const path = f.openAs ? await window.folio.openDialog(f.openAs) : await window.folio.saveDialog(f.saveAs!.replace('{fileName}', String(state.context.fileName ?? 'document')));
      if (!path) return;
      await send('setDialogField', { field: f.name, value: path });
    }
    setBusy(true); setRunning(action);
    await send('applyDialog', { action, label: tr(def.label ?? def.title) });
    setRunning('');
    // a manager of a list opens again, empty, once what the button did is in the document (a refused button leaves the dialog as it was)
    if (def.keepOpen === true || (Array.isArray(def.keepOpen) && def.keepOpen.includes(action))) {
      const { header } = await window.folio.request({ cmd: 'dialogState', scope });
      if (header.ok && header.dialogState === null) {
        const kept = Object.fromEntries((def.keepValues ?? []).map(k => [k, state.values[k]]));
        await send('openDialog', { dialog: state.dialog, ...(state.ids.length ? { ids: state.ids } : {}), ...(def.keepValues ? { values: kept } : {}) });
        if (def.appliedNote) setNotice({ dialog: state.dialog, text: def.appliedNote });
      }
    }
    setBusy(false);
  };
  if (state.dialog === 'aiSettings') return <AiSettings values={state.values} change={change} flush={async()=>{
    await pending.current;
    const message=aiFieldErrors.current.values().next().value;
    if(message)throw Error(message);
  }} close={close} error={error}/>;
  const transform = def.style === 'transform', prefs = def.style === 'preferences';
  // without a document (an app scope) a document's tab is greyed, its fields greyed or not shown
  const alone = state.scope === 'app';
  const activeTab = tab || def.tabs?.[0]?.id || '';
  const holds = (k: string, v: unknown) => Array.isArray(v) ? v.includes(state.values[k]) : state.values[k] === v;
  const matches = (when: Record<string, unknown> | undefined) => Object.entries(when ?? {}).every(([k, v]) => holds(k, v));
  const shown = (f: Field) => !f.hidden && !(alone && f.hideWithoutDocument) && matches(f.when) && (!def.tabs || !!f.everyTab || f.tab === activeTab);
  const labelOf = (f: Field) => {
    if (f.labelWhen) { const { label, ...when } = f.labelWhen; if (matches(when)) return tr(label); }
    const args = f.labelArgs && Object.fromEntries(Object.entries(f.labelArgs).map(([k, v]) => [k, tr(v)]));
    return tr(state.context.facing && f.labelFacing ? f.labelFacing : (f.label ?? f.name), args);
  };
  // a text the dialog cannot go without is asked for before OK (the engine refuses it too)
  const incomplete = def.fields.some(f => (f.type === 'text' || f.type === 'choice') && f.required && matches(f.when) && !String(state.values[f.name] ?? '').trim())
    // (and a row's box it cannot go without: a TOC entry's paragraph style)
    || def.fields.some(f => f.type === 'array' && ((state.values[f.name] as Row[]) ?? []).some(r => (f.fields ?? []).some(sub => sub.required && Object.entries(sub.when ?? {}).every(([k, v]) => r[k] === v) && r[sub.name] === '')));
  // a number being typed that its box cannot take (not a number, out of range, not whole) holds OK back until it is fixed
  const untakable = (f: Field) => {
    const text = state.drafts[f.name];
    if (f.type !== 'number' || text == null || f.unit?.startsWith('length') || f.hidden) return false;
    // read as the engine reads it (a decimal comma, a trailing % or °)
    const t = text.trim().replace(',', '.').replace(/[%°]$/, '').trim(), n = t === '' ? NaN : Number(t);
    return !Number.isFinite(n) || n < f.min || n > f.max || (!!f.integer && !Number.isInteger(n));
  };
  const listed = def.preview?.kind === 'list' ? (preview?.swatches ?? []) : null, textual = def.preview?.kind === 'text';
  // (a print plan's sheets: what OK and the buttons that wait for the preview act on)
  const sheets = def.preview?.kind === 'sheets' ? (preview?.sheets ?? []) : null;
  // (a panel draws the engine's answer its own way: File ▸ Package's plan)
  const panel = def.preview?.kind === 'panel' ? PREVIEW_PANELS[def.preview.panel ?? ''] : undefined;
  // (a computed line does not hold OK back; a picture, a list, sheets and a panel do until there is one; a panel's answer may say no)
  const svg = def.preview && !listed && !sheets && !textual && !panel ? safeSvg(preview?.svg) : null;
  const drawn = textual || ((panel ? !!preview && preview.ok !== false && preview.okAllowed !== false : listed ? listed.length > 0 : sheets ? sheets.length > 0 : !!svg) && !previewing);
  // a name another item of the document has (the item the dialog works on keeps its own)
  const clash = (f: Field) => f.type === 'text' && typeof f.unique === 'string' && (state.choices?.[f.unique] ?? []).some(c => c.label === String(state.values[f.name] ?? '').trim() && c.value !== state.ids[0]);
  const clashes = def.fields.filter(clash);
  const holdsIn = (when: Record<string, unknown> | undefined, r: Row) => Object.entries(when ?? {}).every(([k, v]) => Array.isArray(v) ? v.includes(r[k]) : r[k] === v);
  const short = (def.rowsCheck ?? []).filter(c => { const picked = ((state.values[c.field] as Row[]) ?? []).filter(r => holdsIn(c.where, r));
    return picked.length < (c.min ?? 0) || (!!c.some && !picked.some(r => holdsIn(c.some, r))); });
  const same = (def.distinct ?? []).some(([a, b]) => typeof state.values[a] === 'number' && state.values[a] === state.values[b]);
  const blocked = incomplete || def.fields.some(untakable) || clashes.length > 0 || (!!def.preview && !drawn) || same || short.length > 0 || (!!def.okDisabledWhen && matches(def.okDisabledWhen));
  // a note may name a field ({conflictWith}): the value the engine holds
  const noteArgs = Object.fromEntries(Object.entries(state.values).filter(([, v]) => typeof v === 'string' || typeof v === 'number')) as Record<string, string | number>;
  const fields = def.fields.filter(shown);
  const captureKey = (field: string, value: string) => {
    setNotice(null);
    void send('setDialogField', { field, value });
  };
  const body = <DialogFields def={def} fields={fields} state={state} latestState={current} units={units} busy={busy}
    matches={matches} labelOf={labelOf} change={change} draft={draft} captureKey={captureKey} rowOp={rowOp} />;
  const activeDef = def.tabs?.find(t => t.id === activeTab), tabLabel = activeDef?.label;
  // a summary tab: each other tab's fields with their values as words (off: N/A, as InDesign's Print Summary)
  const summaryText = (f: Field) => {
    if (state.off?.[f.name]) return tr('해당 없음');
    const v = state.values[f.name];
    if (f.type === 'boolean') return v === true ? tr('켬') : tr('끔');
    if (f.type === 'enum') {
      const o = (f.options ?? []).find(x => (typeof x === 'string' ? x : x.value) === v);
      return o === undefined ? String(v) : typeof o === 'string' ? o : o.native ? o.label : tr(o.label);
    }
    return v === '' || v === undefined ? '—' : String(v);
  };
  const summary = activeDef?.summary ? <div data-dialog-summary style={{ overflow: 'auto', maxHeight: 360 }}>
    {(def.tabs ?? []).filter(t => !t.summary).map(t => <section key={t.id} data-summary-tab={t.id}><h3>{tr(t.label)}</h3>
      <table><tbody>{def.fields.filter(f => f.tab === t.id && !f.hidden).map(f => <tr key={f.name} data-summary-key={f.name}><th scope="row">{labelOf(f)}</th><td>{summaryText(f)}</td></tr>)}</tbody></table>
    </section>)}</div> : null;
  // the folder and name joined as the engine joins them (the name without the spaces around it); shown once all are there
  const parts = (def.pathPreview ?? []).map(k => String(state.values[k] ?? '').trim());
  const pathLine = parts.length && parts.every(Boolean) ? parts.reduce(documentPath) : '';
  // what a status panel is given: the values and the button running, a button's action (`run`), an action that goes at once while
  // another request is out (`now`: File ▸ Package's Cancel while it runs), a value set (`set`: back to the choices), the fields' labels
  const panelProps = {
    values: state.values, running, busy, error, run: (action: string) => void run(action),
    now: (action: string) => void window.folio.request({ cmd: 'applyDialog', scope, action }).then(({ header }) => { if (!header.ok) setError(explain(header)); }),
    set: (field: string, value: Value) => change(field, value),
    // (a field of this dialog, else of the dialog `labelsFrom` names: Print Booklet names a print setting as File ▸ Print does)
    labelOf: (name: string) => { const f = def.fields.find(x => x.name === name) ?? (def.labelsFrom ? definitions[def.labelsFrom]?.fields.find(x => x.name === name) : undefined); return f ? labelOf(f) : name; },
  };
  // a dialog in stages that is past its form (a package being made, made or failed): the status panel and the close button only
  if (def.stages && state.values[def.stages.field] !== def.stages.form) {
    return <div className="overlay page-dialog-scrim" onKeyDown={e => handleDialogKey(e, busy, close)}>
      <div className={`modal page-dialog${def.className ? ' ' + def.className : ''}`} ref={box} role="dialog" aria-modal="true" aria-label={tr(def.title)} data-engine-dialog={state.dialog}
        data-stage={String(state.values[def.stages.field])}>
        <h2>{tr(def.title)}</h2>
        {def.status && STATUS_PANELS[def.status]?.(panelProps)}
        {error && <p role="alert" className="error">{error}</p>}
        <div className="actions"><button type="button" data-field="close" onClick={close} disabled={busy}>{def.stages.closeLabel ? tr(def.stages.closeLabel) : def.cancelLabel ? tr(def.cancelLabel) : tr('취소')}</button></div>
      </div>
    </div>;
  }
  return <div className="overlay page-dialog-scrim" onKeyDown={e => handleDialogKey(e, busy, close)}>
    <div className={`modal page-dialog${transform ? ' transform-dialog' : ''}${prefs ? ' preferences-dialog' : ''}${def.className ? ' ' + def.className : ''}`} ref={box} role="dialog" aria-modal="true" aria-label={tr(def.title)} data-engine-dialog={state.dialog}
      style={def.style === 'wide' ? { width: 720, maxWidth: '95vw' } : undefined}>
      <h2>{tr(def.title)}</h2>
      {state.context.baseName && <p>{state.context.baseName}</p>}
      {def.tabs && !prefs && <div role="tablist" className="dialog-tabs">{def.tabs.map(t => <button type="button" role="tab" key={t.id} data-tab={t.id} aria-selected={t.id === activeTab}
        className={t.id === activeTab ? 'active' : undefined} onClick={() => setTab(t.id)}>{tr(t.label)}</button>)}</div>}
      <form onSubmit={e => { e.preventDefault(); void run('ok'); }}>
        {/* Preferences: the categories down the side, one at a time beside them */}
        {prefs && def.tabs ? <div className="preferences-body">
          <nav aria-label={tr('환경 설정 범주')} role="tablist">{def.tabs.map(t => <button type="button" role="tab" key={t.id} data-tab={t.id} data-category={t.id}
            aria-selected={t.id === activeTab} aria-current={t.id === activeTab ? 'page' : undefined} disabled={busy || (alone && !!t.document)}
            onClick={() => { setTab(t.id); setError(''); }}>{tr(t.label)}</button>)}</nav>
          <div className="preferences-panels"><section className={alone ? undefined : activeDef?.className} aria-label={tabLabel ? tr(tabLabel) : undefined}>
            {!fields.some(f => f.group) && tabLabel && <h3>{tr(tabLabel)}</h3>}{body}
            {activeTab === 'namedLocations' && <NamedLocations key={projectRoot} root={projectRoot} />}
            {activeDef?.note && !alone && <p className="differs-note" data-differs={activeDef.differs}>{tr(activeDef.note)}</p>}</section></div>
        </div> : <>{body}{summary}{(def.tabNotes ?? []).filter(n => n.tab === activeTab && matches(n.when))
          .map(n => <p key={n.text} className="muted small" data-tab-note={n.tab}>{tr(n.text, noteArgs)}</p>)}</>}
        {def.pagesNote && (state.context.pages ?? 0) > 1 && <p>{tr(def.pagesNote, { 0: state.context.pages })}</p>}
        {pathLine && <p className="muted small path-line" data-path-preview>{pathLine}</p>}
        {(Array.isArray(def.note) ? def.note : def.note ? [def.note] : []).map(n => typeof n === 'string' ? { text: n, when: undefined, differs: undefined } : n).filter(n => matches(n.when))
          .map(n => <p key={n.text} className={transform ? 'muted small' : n.differs ? 'p-note' : undefined} data-differs={n.differs}>{tr(n.text, { ...noteArgs, ...(state.context as Record<string, string | number>) })}</p>)}
        {short.filter(c => c.message).map(c => <p key={c.field} data-rows-check={c.field}>{tr(c.message!)}</p>)}
        {clashes.map(f => <p role="alert" key={f.name}>{f.uniqueMessage ? tr(f.uniqueMessage) : tr('올바른 값을 넣으세요: {name}', { name: labelOf(f) })}</p>)}
        {def.preview && listed && <div data-engine-preview={previewing ? 'pending' : listed.length ? 'ready' : preview?.ok === false ? 'error' : 'empty'}>
          {preview?.ok === false && <p role="alert">{tr(def.preview.failed)}</p>}
          <p aria-live="polite">{def.preview.count ? tr(def.preview.count, { 0: listed.length }) : listed.length}</p>
          <div style={{ maxHeight: 160, overflow: 'auto' }}>{listed.map(row => <div key={row.name}>{row.name}: {row.percentages.map(v => `${v}%`).join(' / ')}</div>)}</div>
        </div>}
        {def.preview && sheets && <div data-engine-preview={previewing ? 'pending' : sheets.length ? 'ready' : preview?.ok === false ? 'error' : 'empty'}>
          {preview?.ok === false && <p role="alert">{tr(def.preview.failed)}<br />{preview.error}</p>}
          <ol data-engine-plan>{sheets.map(s => <li key={s.face}>{s.cells.map(c => c.name ?? (def.preview?.blank ? tr(def.preview.blank) : '')).join(' · ')} — {s.size[0]} × {s.size[1]} pt</li>)}</ol>
        </div>}
        {/* a line the engine works out from the values (the swatches Convert to Profile would change); the last one stays while it asks again */}
        {def.preview && textual && <p data-field={def.preview.field ?? 'preview'} data-engine-preview={previewing ? 'pending' : preview?.ok === false ? 'error' : preview?.values ? 'ready' : 'empty'}
          className={preview?.ok === false ? 'error' : undefined} aria-live="polite">
          {preview?.ok === false ? tr(def.preview.failed, { 0: preview.error ?? '' }) : preview?.values ? tr(def.preview.text ?? '', preview.values) : ''}</p>}
        {def.preview && panel && <div data-engine-preview={previewing && !preview ? 'pending' : preview?.ok === false ? 'error' : preview ? 'ready' : 'empty'}>
          {preview?.ok === false ? <p role="alert">{tr(def.preview.failed, { 0: preview.error ?? '' })}</p>
            : preview ? panel({ preview, values: state.values, set: (field, value) => change(field, value as Value) }) : <p className="muted">{tr(def.preview.pending)}</p>}
        </div>}
        {def.preview && !listed && !sheets && !textual && !panel && <div>
          <div>{tr(def.preview.title)}</div>
          <div data-engine-preview={previewing ? 'pending' : svg ? 'ready' : preview?.ok === false ? 'error' : 'empty'}
            style={{ background: '#fff', color: String(state.values.color ?? '#000'), border: '1px solid #8886', borderRadius: 4, padding: 8, minHeight: 64, overflow: 'auto', display: 'flex', alignItems: 'center' }}>
            {svg ? <img alt={tr(def.preview.alt)} data-engine-preview-svg src={`data:image/svg+xml;charset=utf-8,${encodeURIComponent(svg)}`} style={{ maxWidth: '100%' }} />
              : <span style={{ color: '#666' }}>{previewing ? tr(def.preview.pending) : preview?.ok === false ? tr(def.preview.failed) : tr(def.preview.empty)}</span>}
          </div>
          {preview?.ok === false && preview.error && <p role="alert" data-engine-preview-error style={{ margin: '6px 0 0' }}>{preview.error}</p>}
          {preview?.notice && def.preview.notices?.[preview.notice] && <p role="status" data-engine-preview-notice style={{ margin: '6px 0 0' }}>{tr(def.preview.notices[preview.notice], { 0: preview.font ?? '' })}</p>}
        </div>}
        {error && <p role="alert" className="error">{error}</p>}
        {/* the engine's question (the file exists: replace it?); No goes back to the dialog with its values */}
        {state.confirm && def.confirm && <div role="alertdialog" aria-label={tr(def.confirm.title)} data-confirm>
          <p>{tr(def.confirm.message, { 0: state.confirm.name })}</p>
          <button type="button" disabled={busy} onClick={() => void run(def.confirm!.action)}>{tr(def.confirm.yes)}</button>
          <button type="button" disabled={busy} onClick={() => change(def.fields.find(f => !f.hidden && f.type === 'text')?.name ?? '', state.values[def.fields.find(f => !f.hidden && f.type === 'text')?.name ?? ''])}>{tr(def.confirm.no)}</button>
        </div>}
        {!error && notice?.dialog === state.dialog && <p role="status">{tr(notice.text)}</p>}
        {/* what a button that keeps the dialog open answered (the print job sent), with the buttons that act on it */}
        {def.status && STATUS_PANELS[def.status]?.(panelProps)}
        <div className="actions"><button type="button" onClick={close} disabled={busy}>{def.cancelLabel ? tr(def.cancelLabel) : tr('취소')}</button>
          {def.buttons?.map(b => <button type="button" key={b.field} data-field={b.field} disabled={busy || !!state.confirm || (!!b.needsPreview && !drawn) || [b.disabledWhen ?? []].flat().some(c => matches(c))}
            onClick={() => b.screen ? void send('cancelDialog').then(() => finished.current?.(state.dialog, { screen: b.screen })) : b.set ? change(b.set.field, b.set.value) : void run(b.action ?? 'ok')}>{tr(b.label)}</button>)}
          <button className="primary" type="submit" data-field="ok" disabled={busy || blocked || !!state.confirm}>{busy ? tr('적용 중…') : def.okLabel ? tr(def.okLabel) : tr('확인')}</button></div>
      </form>
    </div>
  </div>;
}

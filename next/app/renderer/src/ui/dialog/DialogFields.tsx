import type { RefObject } from 'react';
import { tr } from '../../i18n';
import { parseLength, unitOf } from '../../inspect';
import { NumberField } from '../controls/numberfield';
import { formatInteger, formatNumeric, lengthSpec, parseInteger, parseNumeric } from '../controls/lengthfield';
import { ROW_EDITORS } from '../dialog-editors';
import { keyLabel, shortcutSpec } from '../keys';
import type { Definition, Field, Row, State, Units, Value } from './schema';

type Props = {
  def: Definition;
  fields: Field[];
  state: NonNullable<State>;
  latestState: RefObject<State>;
  units: Units;
  busy: boolean;
  matches: (when: Record<string, unknown> | undefined) => boolean;
  labelOf: (field: Field) => string;
  change: (field: string, value: Value) => void;
  draft: (field: string, text: string | null) => void;
  captureKey: (field: string, key: string) => void;
  rowOp: (field: Field, row: 'add' | 'remove' | 'move', at?: number, to?: number) => void;
};

/** Draw the fields on the current tab, with the same controls for a field and a cell in a row. */
export function DialogFields({ def, fields, state, latestState, units, busy, matches, labelOf, change, draft, captureKey, rowOp }: Props) {
  const transform = def.style === 'transform', prefs = def.style === 'preferences';
  const alone = state.scope === 'app';
  // lengths are kept in points and shown in the ruler units, or in the units the dialog holds (`unitFields`: New Document's unit, the
  // ruler units Preferences > Units & Increments is choosing); a unit field of the document's is not used without one
  const unitFields = typeof def.unitFields === 'string' ? { horizontal: def.unitFields, vertical: def.unitFields } : def.unitFields;
  const unitIn = (name: string, ruler: string) => alone && def.fields.find(f => f.name === name)?.document ? ruler : String(state.values[name] ?? ruler);
  const u = unitFields ? { horizontal: unitIn(unitFields.horizontal, units.horizontal), vertical: unitIn(unitFields.vertical, units.vertical) } : units;
  const unitName = (f: Field) => f.unit === 'length-h' ? u.horizontal : f.unit === 'length-v' ? u.vertical : f.unit === 'length-pt' ? 'Points' : null;
  const suffixOf = (f: Field) => f.suffix ?? (unitName(f) ? unitOf(unitName(f)!).suffix : f.unit === 'angle' ? '°' : f.unit === 'percent' ? '%' : '');
  /** The box of a field at a path: a top field (with the typed text kept in the engine) or a row's sub-field. */
  const numeric = (f: Field, at: string, value: Value, disabled: boolean, label = labelOf(f)) => {
    const length = unitName(f) ? unitOf(unitName(f)!) : null;
    // Preferences: a length shows and takes its unit in the box, as the dialog always did ("2 pt", "0p6", "3 mm"); the box is the field
    if (prefs && length) {
      const spec = lengthSpec(unitName(f)!);
      return <NumberField value={Number(value)} onCommit={v => change(at, v)} disabled={disabled} label={label} inputData={{ 'data-field': at }}
        min={f.min} max={f.max} step={spec.step} parse={spec.parse} format={spec.format} decimals={3} width={190} inDialog />;
    }
    const k = length ? length.perPoint : 1, digits = length ? Math.max(length.decimals, 3) : 4;
    // a length is kept in points and shown in the ruler unit, as a number with the unit written beside the box
    // a length may be typed with its own unit ("18 pt", "1p6", "5mm"), as the screen's length boxes take it
    // (a bare number is in the unit the box shows: the ruler's, or the dialog's own `unitFields`)
    const shownIn = unitName(f) ?? units.horizontal;
    const common = f.integer ? { parse: parseInteger, format: formatInteger, decimals: 0 }
      : length ? { parse: (text: string) => { const pt = parseLength(text, shownIn); return pt === null ? null : pt * k; }, format: (n: number) => String(Number(n.toFixed(digits))), decimals: digits }
        : f.unit ? { parse: parseNumeric, format: formatNumeric, decimals: 4 } : { decimals: 4 };
    // the text a box shows when it takes focus is the value, not an entry: sending it would put an older value over one the engine set since
    const typed = (text: string | null) => {
      const now = latestState.current;
      if (text !== null && now?.drafts[f.name] == null && Number.parseFloat(text) === Number((Number(now?.values[f.name]) * k).toFixed(digits))) return;
      draft(f.name, text);
    };
    const drafts = at === f.name ? { textValue: state.drafts[f.name] ?? null, onTextChange: typed } : {};
    const mark = prefs ? { inputData: { 'data-field': at } as Record<`data-${string}`, string> } : { fieldId: at };
    return <NumberField value={Number(value) * k} onCommit={v => change(at, f.integer ? Math.round(v) : v / k)} {...drafts} disabled={disabled}
      label={label} {...mark} min={f.min * k} max={f.max * k} step={1} width={transform ? 120 : prefs ? 190 : at === f.name ? 180 : '100%'} inDialog {...common} />;
  };
  const control = (f: Field, at: string, value: Value, disabled: boolean, aria = labelOf(f)) => {
    if (f.type === 'boolean') return <input type="checkbox" data-field={at} aria-label={aria} disabled={disabled} checked={Boolean(value)} onChange={e => change(at, e.target.checked)} />;
    if (f.type === 'enum' && f.grid) return <div role="radiogroup" className="dialog-grid" data-field={at} aria-label={aria} style={{ gridTemplateColumns: `repeat(${f.grid},14px)` }}>
      {(f.options ?? []).map(o => { const v = typeof o === 'string' ? o : o.value, label = typeof o === 'string' ? o : tr(o.label);
        return <button type="button" role="radio" key={v} data-value={v} aria-checked={value === v} aria-label={label} title={label} disabled={disabled}
          className={value === v ? 'on' : undefined} onClick={() => change(at, v)} />; })}</div>;
    // (an option `current` is listed only while it is the value; one `fixedExcept` does not take is greyed)
    if (f.type === 'enum') return <select data-field={at} aria-label={aria} disabled={disabled} value={String(value)} onChange={e => change(at, e.target.value)}>
      {(f.options ?? []).filter(o => typeof o === 'string' || !o.current || o.value === value).map(o => { const v = typeof o === 'string' ? o : o.value,
        off = (!!f.fixedExcept && !f.fixedExcept.includes(v) && state.initial?.[f.name] !== v) || (state.offOptions?.[f.name] ?? []).includes(v);
        return <option key={v} value={v} disabled={off}>{typeof o === 'string' ? o : o.native ? o.label : tr(o.label)}</option>; })}</select>;
    // a choice lists the document's own items (their names are not translated); an `only` item is offered only while it is the value ([Custom])
    if (f.type === 'choice') return <select data-field={at} aria-label={aria} disabled={disabled} size={f.size} value={String(value)} onChange={e => change(at, e.target.value)}>
      {f.none !== undefined && (!f.noneWhenEmpty || !(state.choices?.[f.source ?? ''] ?? []).length) && <option value={f.noneValue ?? ''}>{tr(f.none)}</option>}
      {/* (a screen text of the engine's list may name the item: "{0} (default)") */}
      {(state.choices?.[f.source ?? ''] ?? []).filter(o => !o.only || o.value === value).map(o => <option key={o.value} value={o.value}>{o.translate ? tr(o.label, o.args as Record<string, string> | undefined) : o.label}</option>)}
      {f.custom !== undefined && value === '__custom' && <option value="__custom">{tr(f.custom)}</option>}</select>;
    const shown = (text: string) => f.hidePrefix && text.startsWith(f.hidePrefix) ? text.slice(f.hidePrefix.length) : text;
    // a key pressed (Keyboard Shortcuts): the engine takes it normalized and works out its conflict; the box shows what the engine holds
    // (no early echo, so a conflict and the key show together)
    if (f.type === 'key') return <input type="text" readOnly data-field={at} aria-label={aria} disabled={disabled} value={keyLabel(String(value || ''))}
      onKeyDown={e => { e.preventDefault(); e.stopPropagation(); captureKey(at, shortcutSpec(e) ?? ''); }} />;
    if (f.type === 'color') return <input type="color" data-field={at} aria-label={aria} disabled={disabled} value={String(value)} onChange={e => change(at, e.target.value)} />;
    if (f.type === 'text' && f.multiline) return <textarea data-field={at} aria-label={aria} disabled={disabled} rows={f.rows ?? 5} maxLength={f.maxLength} spellCheck={f.mono ? false : undefined}
      placeholder={f.placeholder} style={f.mono ? { width: '100%', fontFamily: 'monospace', boxSizing: 'border-box' } : undefined} value={shown(String(value))} onChange={e => change(at, e.target.value)} />;
    // a path the system's folder window fills (the engine checks what it is given, from there or typed)
    if (f.type === 'text' && f.choose) return <span className="pkg-dest">
      <input type="text" data-field={at} aria-label={aria} disabled={disabled} maxLength={f.maxLength} value={String(value)} onChange={e => change(at, e.target.value)} />
      <button type="button" data-field={`${at}/choose`} disabled={disabled || busy} onClick={() => void window.folio.chooseFolder(f.chooseTitle ? tr(f.chooseTitle) : undefined, String(value) || undefined)
        .then(folder => { if (folder) change(at, folder); })}>{tr(f.choose)}</button></span>;
    if (f.type === 'text') return <input type="text" data-field={at} aria-label={aria} disabled={disabled} maxLength={f.maxLength} placeholder={f.placeholder} value={shown(String(value))} onChange={e => change(at, e.target.value)} />;
    return numeric(f, at, value, disabled, aria);
  };
  const rows = (f: Field) => {
    const list = (state.values[f.name] as Row[]) ?? [], subs = (f.fields ?? []).filter(sub => !sub.hidden), gone = alone && !!f.document;
    // a fixed list (the document's languages, its inks) has no add, remove and move buttons
    const fixed = !!f.fixedRows, removeOnly = f.rowButtons === 'remove';
    return <fieldset key={f.name} data-field={f.name} disabled={gone}><legend>{labelOf(f)}</legend>
      {list.map((r, i) => {
        const holdsRow = (when: Record<string, unknown> | undefined) => Object.entries(when ?? {}).every(([k, v]) => Array.isArray(v) ? v.includes(r[k]) : r[k] === v);
        const here = subs.filter(sub => holdsRow(sub.when));
        // (a row's own cell names it: the ink of a mixed ink row, which is the document's name and not translated)
        const label = (sub: Field) => sub.labelFrom ? String(r[sub.labelFrom] ?? '') : sub.labelArg ? tr(sub.label ?? sub.name, { 0: String(r[sub.labelArg] ?? '') }) : labelOf(sub);
        // (in a fixed list a cell named by its column alone is named once, above the first row: Preferences > Dictionary's quotation marks)
        const shownLabel = (sub: Field) => fixed && i > 0 && !sub.labelFrom && !sub.labelArg ? '' : label(sub);
        const off = (sub: Field) => !!sub.disabled || (!!sub.disabledWhen && holdsRow(sub.disabledWhen));
        return <div key={i} data-row={i} style={{ display: 'grid', gridTemplateColumns: `repeat(${here.length},minmax(0,1fr))${fixed ? '' : removeOnly ? ' auto' : ' auto auto auto'}`, gap: 8, alignItems: 'end' }}>
        {here.map(sub => sub.type === 'boolean'
          ? <label className="page-check" key={sub.name}>{control(sub, `${f.name}/${i}/${sub.name}`, r[sub.name], off(sub), label(sub))}{shownLabel(sub)}</label>
          : <label key={sub.name} style={{ display: 'grid', gap: 4, minWidth: 0 }}>{shownLabel(sub)}{control(sub, `${f.name}/${i}/${sub.name}`, r[sub.name], off(sub), label(sub))}</label>)}
        {!fixed && <>
        <button type="button" aria-label={f.removeLabel ? tr(f.removeLabel) : tr('행 삭제')} data-field={`${f.name}/${i}/remove`} disabled={busy || list.length <= (f.minRows ?? 0)} onClick={() => rowOp(f, 'remove', i)}>−</button>
        {!removeOnly && <><button type="button" aria-label={tr('위로 이동')} data-field={`${f.name}/${i}/up`} disabled={busy || i === 0} onClick={() => rowOp(f, 'move', i, i - 1)}>↑</button>
        <button type="button" aria-label={tr('아래로 이동')} data-field={`${f.name}/${i}/down`} disabled={busy || i === list.length - 1} onClick={() => rowOp(f, 'move', i, i + 1)}>↓</button></>}
        </>}
      </div>; })}
      {!fixed && !removeOnly && <button type="button" data-field={`${f.name}/add`} disabled={busy || list.length >= (f.maxRows ?? 1000)} onClick={() => rowOp(f, 'add')}>{f.addLabel ? tr(f.addLabel) : tr('행 추가')}</button>}
    </fieldset>;
  };
  const row = (f: Field) => {
    // (a field the engine has put off for the values now says why: a print setting that does not apply)
    const offWhy = state.off?.[f.name];
    const disabled = !!f.disabled || !!offWhy || (!!f.disabledWhen && matches(f.disabledWhen)) || (alone && !!f.document), value = state.values[f.name];
    const why = f.disabled ? { 'aria-disabled': true, title: f.disabledNote ? tr(f.disabledNote) : undefined } : offWhy ? { title: tr(offWhy), 'data-off': f.name } : {};
    if (f.type === 'array' && f.editor && ROW_EDITORS[f.editor]) return <div key={f.name} data-field={f.name}>
      {ROW_EDITORS[f.editor]({ rows: (state.values[f.name] as Row[]) ?? [], change: list => change(f.name, list), choices: state.choices ?? {}, disabled: busy })}</div>;
    if (f.type === 'array') return rows(f);
    if (f.type === 'boolean' && f.radio) return <div key={f.name} role="radiogroup">{[true, false].map((on, i) => <label className="page-check" key={String(on)}>
      <input type="radio" name={f.name} data-field={f.name} disabled={disabled} checked={value === on} onChange={() => change(f.name, on)} />{tr(f.radio![i])}</label>)}</div>;
    if (f.type === 'boolean') return <label className="page-check" key={f.name} {...why}>{control(f, f.name, value, disabled)}{labelOf(f)}</label>;
    // (a grid of buttons is not one control a label can point at)
    if (f.type === 'enum' && f.grid) return <div className="dialog-grid-row" key={f.name}>{labelOf(f)}{control(f, f.name, value, disabled)}</div>;
    if (f.type !== 'number') return prefs ? <label key={f.name} {...why}>{labelOf(f)}<span className="td-field">{control(f, f.name, value, disabled)}</span></label>
      : <label key={f.name} {...why}>{labelOf(f)}{control(f, f.name, value, disabled)}</label>;
    const suffix = prefs && unitName(f) ? '' : suffixOf(f);
    return transform || prefs
      ? <label key={f.name} {...why}>{labelOf(f)}<span className="td-field">{numeric(f, f.name, value, disabled)}{suffix && <em>{suffix}</em>}</span></label>
      : <label key={f.name} {...why}>{labelOf(f)}{numeric(f, f.name, value, disabled)}{suffix}</label>;
  };
  const groups = [...new Set(fields.map(f => f.group ?? ''))];
  const grouped = groups.map(group => {
    const rows = fields.filter(f => (f.group ?? '') === group).map(row);
    return group ? <fieldset key={group} data-group={group} className={prefs ? 'preference-group' : undefined}><legend>{tr(group)}</legend>{rows}</fieldset> : <div key="-">{rows}</div>;
  });
  // (the groups in `columns` columns: New Document)
  return def.columns ? <div style={{ display: 'grid', gridTemplateColumns: `repeat(${def.columns},minmax(0,1fr))`, gap: '0 16px', alignItems: 'start' }}>{grouped}</div> : grouped;
}

import { t as tr } from '../../i18n';
import './issue.css';

type Page = {width: number; height: number; items: {kind: string; box: [number, number, number, number]}[]};

export function IssuePages({preview, values, set}: {
  preview: Record<string, unknown>; values: Record<string, unknown>;
  set: (field: string, value: number[] | Record<string, string>) => void;
}) {
  const pages = (preview.pages ?? []) as Page[];
  const selected = values.repeatPages as number[];
  const variables = values.variables as Record<string,string>;
  return <div className="issue-preview">
    <fieldset><legend>{tr('반복 쪽')}</legend>
      <div className="issue-pages">{pages.map(({width,height,items}, i) => {
        const n = i + 1;
        const picked = selected.includes(n);
        return <button type="button" key={n} data-issue-page={n} aria-label={tr('{0}쪽', {0:n})} aria-pressed={picked}
          onClick={() => set('repeatPages', picked ? selected.filter(p => p !== n) : [...selected,n])}>
          <svg viewBox={`0 0 ${width} ${height}`} aria-hidden="true">
            <rect width={width} height={height} fill="white" />
            {items.map(({kind,box:[x,y,w,h]}, k) => <rect key={k} x={x} y={y} width={w} height={h}
              fill={kind === 'TextFrame' ? '#8c9bad' : '#d9dfdf'} stroke="#6a7787" strokeWidth="2" />)}
          </svg><span>{n}</span>
        </button>;
      })}</div>
    </fieldset>
    {values.textVariables === true && Object.entries((preview.variables ?? {}) as Record<string,string>).map(([name, value]) =>
      <label key={name}>{name}<input value={variables[name] ?? value} onChange={e => set('variables', {...variables,[name]:e.target.value})} /></label>)}
  </div>;
}

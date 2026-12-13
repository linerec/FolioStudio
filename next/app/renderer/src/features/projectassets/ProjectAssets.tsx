import { useEffect, useRef, useState } from 'react';
import { t as tr } from '../../i18n';
import { documentPath, size } from '../../project';
import { findItem } from '../../inspect';
import type { AppContext } from '../../app/context';
import './projectassets.css';

type Kind = 'link' | 'embedded' | 'preview' | 'font' | 'file';
type Status = 'unconfigured' | 'ok' | 'missing' | 'changed' | 'named' | 'pending' | 'unused';
interface Usage { document: string; reference: string; object: string | null; graphic: string | null; page: string | null; kind: Kind }
interface Asset { key: string; path: string | null; name: string; kind: Kind; bytes: number | null; sha256: string | null; status: Status; duplicate: boolean; uses: Usage[] }
interface Inventory { sequence: number; canUndo: boolean; assets: Asset[]; duplicates: string[][]; issues: string[] }
async function query(path: string, verify: boolean, detail?: string, verifyOnOpen = false) {
  const { header } = await window.folio.request({ cmd: 'projectAssets', path, verify, verifyOnOpen, pages: !!detail, detail });
  if (!header.ok) throw Error(String(header.error));
  return { ...header.inventory, sequence: header.verification?.sequence ?? 0, canUndo: !!header.canUndo } as Inventory;
}

function mergeStatuses(base: Inventory, other: Inventory | null): Inventory {
  if (!other || other.sequence < base.sequence) return base;
  const rows = new Map(other.assets.map(row => [row.key, row]));
  return { ...base, sequence: other.sequence, assets: base.assets.map(row => {
    const latest = rows.get(row.key);
    return latest ? { ...row, status: latest.status } : row;
  }) };
}

function Thumb({ root, asset }: { root: string; asset: Asset }) {
  const el = useRef<HTMLSpanElement>(null);
  const [src, setSrc] = useState<string | null>(null);
  useEffect(() => {
    let live = true;
    setSrc(null);
    if (!asset.path || !/\.(svg|png|jpe?g|webp|tiff?|gif|bmp)$/i.test(asset.path) || asset.status === 'missing' || asset.key.startsWith('named:') || asset.status === 'named') return;
    const rel = asset.path;
    const observer = new IntersectionObserver(entries => {
      if (entries.some(e => e.isIntersecting)) {
        observer.disconnect();
        void window.folioProject.assetThumbnail(root, rel).then(img => { if (live) setSrc(img); }).catch(() => {});
      }
    });
    if (el.current) observer.observe(el.current);
    return () => { live = false; observer.disconnect(); };
  }, [root, asset.path, asset.status, asset.sha256]);
  return <span className="asset-thumb" ref={el}>{src ? <img src={src} alt="" /> : asset.kind === 'font' ? 'Aa' : '◇'}</span>;
}

export function ProjectAssets({ context, root }: { context: AppContext; root: string }) {
  const [revision, refresh] = useState(0);
  const [inventory, setInventory] = useState<Inventory | null>(null);
  const [filter, setFilter] = useState('all');
  const [search, setSearch] = useState('');
  const [key, select] = useState<string | null>(null);
  const [details, setDetails] = useState<Usage[] | null>(null);
  const [usageIndex, setUsageIndex] = useState(0);
  const [job, setJob] = useState<{ usage: Usage; relink: boolean } | null>(null);
  const [error, setError] = useState('');
  const [busy, setBusy] = useState(false);
  const [canUndo, setUndo] = useState(false);
  const ctx = useRef(context);
  ctx.current = context;
  const active = context.realDoc?.folio?.document.path;
  const asset = inventory?.assets.find(row => row.key === key);
  const usage = (details ?? asset?.uses)?.[usageIndex];
  useEffect(() => {
    let active = true;
    const unsubscribe = window.folio.onEvent(event => {
      if (event.event !== 'project-assets-verified') return;
      void query(root, false).then(quick => {
        if (!active) return;
        setInventory(current => current && mergeStatuses(current, quick));
      }).catch(err => { if (active) setError(String(err)); });
    });
    return () => { active = false; unsubscribe(); };
  }, [root]);
  const statuses = { unconfigured: tr('이 컴퓨터에 위치가 설정되지 않음'), ok: tr('정상'), missing: tr('없음'), changed: tr('내용이 바뀜'), named: tr('이름 붙인 위치'), pending: tr('확인 전'), unused: tr('안 쓰는 것') };
  const kinds = { link: tr('링크'), embedded: tr('포함된 파일'), preview: tr('미리보기'), font: tr('글꼴'), file: tr('파일') };
  useEffect(() => {
    let live = true;
    setError('');
    void (async () => {
      const quick = await query(root, false);
      if (!live) return;
      setInventory(current => current && current.sequence > quick.sequence ? mergeStatuses(quick, current) : quick);
      const verified = await query(root, true, undefined, revision === 0);
      if (live) {
        setInventory(current => current && current.sequence > verified.sequence ? mergeStatuses(verified, current) : verified);
        setUndo(verified.canUndo);
      }
    })().catch(e => { if (live) setError(String(e)); });
    return () => { live = false; };
  }, [root, revision]);
  useEffect(() => {
    let live = true;
    setDetails(null);
    setUsageIndex(0);
    if (key) void query(root, false, key).then(data => {
      if (live) setDetails(data.assets.find(row => row.key === key)?.uses ?? []);
    }).catch(e => { if (live) setError(String(e)); });
    return () => { live = false; };
  }, [root, key, revision]);
  useEffect(() => {
    if (!job || active !== job.usage.document) return;
    const { usage: target, relink } = job;
    let live = true;
    void (async () => {
      const current = ctx.current;
      if (target.object) {
        const pages = [...(current.realDoc?.pages ?? [])];
        pages.sort((a,b) => Number(b.name === target.page) - Number(a.name === target.page));
        for (const pg of pages) {
          const hit = findItem(await current.store.load(pg.index), target.object);
          if (!live) return;
          if (hit) {
            current.setSelection([{ page: pg.index, id: target.object, content: false }]);
            current.vp.scrollToTarget({page: pg.index, bounds: hit.item.bounds});
            break;
          }
        }
      }
      if (live && relink && target.graphic && current.editable) {
        const [file] = await window.folio.placeDialog();
        if (live && file) await current.runEdit(tr('다시 연결'), [{op: 'relinkGraphic', id: target.graphic, file}]);
      }
    })().catch(e => { if (live) setError(String(e)); }).finally(() => { if (live) setJob(null); });
    return () => { live = false; };
  }, [active, job, context.realInfo]);
  function visit(target: Usage, relink: boolean) {
    if (target.document.toLowerCase().endsWith('.foliobook')) return context.bookMenu.openFile(target.document);
    if (target.document.toLowerCase().endsWith('.foliolibrary')) return context.libraryMenu.openFile(target.document);
    setJob({usage: target, relink});
    if (target.document !== active) void context.open(documentPath(root, target.document));
  }
  async function action(which: 'merge' | 'undo' | 'trash') {
    if (!asset?.path && which !== 'undo') return;
    setBusy(true);
    setError('');
    try {
      if (which === 'trash') {
        if (!await window.folioProject.trashAsset(root, asset!.path!)) return;
      } else {
        const {header} = await window.folio.request({cmd: 'projectMergeAssets', path: root, keep: asset?.path, undo: which === 'undo'});
        if (!header.ok) throw Error(String(header.error));
        setUndo(!!header.canUndo);
      }
      refresh(n => n + 1);
    } catch (e) { setError(String(e)); } finally { setBusy(false); }
  }
  const rows = (inventory?.assets ?? []).filter(row =>
    (filter === 'all' || (filter === 'duplicate' ? row.duplicate : (row.status === filter || (filter === 'missing' && row.status === 'unconfigured')))) &&
    row.name.toLocaleLowerCase().includes(search.toLocaleLowerCase()));
  const group = inventory?.duplicates.find(paths => key && paths.includes(key));
  const groupRows = inventory?.assets.filter(row => group?.includes(row.key)) ?? [];
  const mutable = !inventory?.issues.length && groupRows.every(row =>
    ['ok', 'unused'].includes(row.status) && !/\.folio(book|library)?$/i.test(row.key) &&
    (row.key === key || row.uses.every(u => /\.folio$/i.test(u.document))));
  const canMerge = mutable && groupRows.some(row => row.key !== key && row.uses.length > 0);
  return <section className="project-assets" data-project-assets>
    <div className="asset-tools"><input type="search" aria-label={tr('이름 검색')} placeholder={tr('이름 검색')} value={search} onChange={e => setSearch(e.target.value)} />
      <select aria-label={tr('걸러 보기')} value={filter} onChange={e => setFilter(e.target.value)}>
        <option value="all">{tr('전체')}</option><option value="unused">{tr('안 쓰는 것')}</option><option value="missing">{tr('없는 것')}</option>
        <option value="changed">{tr('바뀐 것')}</option><option value="duplicate">{tr('중복')}</option></select>
      <button title={tr('새로 고침')} aria-label={tr('새로 고침')} onClick={() => refresh(n => n+1)}>↻</button></div>
    {error && <p role="alert">{error}</p>}
    {!!inventory?.issues.length && <p role="status" title={inventory.issues.join('\n')}>{tr('읽지 못한 항목 {0}개', {0:inventory.issues.length})}</p>}
    <div className="asset-list"><table><thead><tr>{[tr('이름'), tr('종류'), tr('크기'), tr('쓰인 횟수'), tr('상태')].map(label => <th key={label}>{label}</th>)}</tr></thead>
      <tbody>{rows.map(row => <tr key={row.key} aria-selected={key === row.key} onClick={() => select(row.key)}>
        <td><button title={row.path ?? row.name} onClick={() => select(row.key)}><Thumb root={root} asset={row}/><span>{row.name}</span></button></td>
        <td>{kinds[row.kind]}</td><td>{row.bytes == null ? '—' : size(row.bytes)}</td><td>{row.uses.length}</td><td>{row.status === 'unconfigured' && row.path?.startsWith('@')
          ? tr("이 컴퓨터에 '{0}' 위치가 설정되지 않음", {0:row.path.slice(1).split('/')[0]}) : statuses[row.status]}</td></tr>)}</tbody></table>
      {!rows.length && <p>{inventory ? tr('표시할 자산이 없습니다.') : tr('확인 중')}</p>}</div>
    {asset && <div className="asset-details"><strong>{tr('쓰인 곳')}</strong><small title={asset.path ?? asset.name}>{asset.path ?? asset.name}</small>
      <div className="asset-uses">{(details ?? asset.uses).map((u, i) => <button key={i} aria-pressed={usageIndex === i} onClick={() => {setUsageIndex(i); visit(u, false);}}>
        {u.document}{u.page != null && ' · '+tr('{0}쪽', {0:u.page})}{u.object && ' · '+u.object}</button>)}</div></div>}
    <div className="asset-actions">
      <button disabled={busy || !usage?.graphic || usage.kind !== 'link'} onClick={() => usage && visit(usage,true)}>{tr('다시 연결')}</button>
      <button disabled={busy || !canMerge} onClick={() => void action('merge')}>{tr('이 파일로 합치기')}</button>
      <button disabled={busy || !canUndo} onClick={() => void action('undo')}>{tr('합치기 취소')}</button>
      <button disabled={busy || asset?.status !== 'unused' || ['preview','embedded'].includes(asset.kind)} onClick={() => void action('trash')}>{tr('휴지통으로')}</button></div>
  </section>;
}

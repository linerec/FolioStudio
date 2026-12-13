import { useEffect, useRef, useState } from 'react';
import type { DocumentSummary } from '../engine';
import { currentLanguage, tr } from '../i18n';
import type { ReactNode } from 'react';
import './recovery.css';

type Entry = { project: string; document: string; path: string; time: string; changed: boolean; generation: number };
const key = (entry: Entry) => JSON.stringify([entry.project, entry.document, entry.generation]);

export async function recoveryRequest(cmd: string, fields: Record<string, unknown> = {}) {
  const { header } = await window.folio.request({ cmd, ...fields });
  if (!header.ok) throw new Error(header.error);
  return header;
}

function Modal({ title, children, kind }: { title: string; children: ReactNode; kind: string }) {
  const ref = useRef<HTMLDialogElement>(null);
  useEffect(() => { const d = ref.current!; d.showModal(); return () => d.close(); }, []);
  return <dialog ref={ref} className="recovery-dialog" data-recovery={kind} aria-label={title} onCancel={e => e.preventDefault()}>
    <h2>{title}</h2>{children}
  </dialog>;
}

export function useRecovery(project: string | undefined, opened: number, reopen: () => Promise<void>, show: (doc: DocumentSummary) => void, flash: (s: string) => void) {
  const [stopped, setStopped] = useState(false);
  const [entries, setEntries] = useState<Entry[]>([]);
  const [interval, setIntervalValue] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');
  const [scan, rescan] = useState(0);
  useEffect(() => {
    let live = true;
    const off = window.folio.onEvent(e => {
      if (e.event === 'engine-exit') { setStopped(true); setIntervalValue(null); setError(''); }
    });
    // The child can exit before React subscribes.
    void window.folio.engineStopped().then(failed => { if (live && failed) setStopped(true); });
    return () => { live = false; off(); };
  }, []);
  useEffect(() => {
    let live = true;
    setEntries([]);
    if (!stopped) recoveryRequest('recovery.list', { project }).then(r => {
      if (live) setEntries(r.documents as Entry[]);
    }).catch(e => { if (live) flash(e.message); });
    return () => { live = false; };
  }, [project, opened, stopped, scan]);
  const act = async (action: () => Promise<void>) => {
    if (busy) return;
    setBusy(true); setError('');
    try { await action(); } catch (e) { setError(String((e as Error).message ?? e)); }
    finally { setBusy(false); }
  };
  const status = error && <p role="alert">{error}</p>;
  const remove = (entry: Entry) => setEntries(rows => rows.filter(e => key(e) !== key(entry)));
  const openRecoverySettings = async () => {
    try { const r = await recoveryRequest('recovery.interval'); setIntervalValue(String(r.seconds)); setError(''); }
    catch (e) { flash(String((e as Error).message)); }
  };
  let recoveryDialog: ReactNode = null;
  if (stopped) recoveryDialog = <Modal title={tr('엔진이 멈췄습니다')} kind="stopped">
    <p>{tr('다시 시작하면 열려 있던 문서와 복구본을 확인합니다.')}</p>{status}
    <button disabled={busy} data-recovery="restart" onClick={() => void act(async () => {
      await window.folio.restartEngine(); await reopen(); setStopped(false); rescan(n => n + 1);
    })}>{tr('다시 시작')}</button>
  </Modal>;
  else if (entries.length) recoveryDialog = <Modal title={tr('문서 복구')} kind="list">
    {entries.map(entry => <section key={key(entry)}>
      <strong>{entry.path}</strong><time>{new Date(entry.time).toLocaleString(currentLanguage())}</time>
      {entry.changed && <p>{tr('복구본을 만든 뒤 원본 파일이 바뀌었습니다.')}</p>}
      <footer>
        <button disabled={busy} data-recovery="restore" onClick={() => void act(async () => {
          const r = await recoveryRequest('recovery.restore', entry); show(r.document); remove(entry);
        })}>{tr('복구')}</button>
        <button disabled={busy} data-recovery="discard" onClick={() => void act(async () => {
          await recoveryRequest('recovery.discard', entry); remove(entry);
        })}>{tr('버리기')}</button>
        <button disabled={busy} data-recovery="later" onClick={() => { remove(entry); setError(''); }}>{tr('나중에')}</button>
      </footer>
    </section>)}{status}
  </Modal>;
  else if (interval !== null) recoveryDialog = <Modal title={tr('자동 저장 간격')} kind="settings">
    <form onSubmit={e => { e.preventDefault(); void act(async () => {
      await recoveryRequest('recovery.setInterval', { seconds: Number(interval) }); setIntervalValue(null);
    }); }}>
      <label>{tr('마지막 편집 뒤 대기 시간(초, 0은 끔)')} <input required type="number" min="0" step="1" value={interval} onChange={e => setIntervalValue(e.target.value)} /></label>
      {status}<footer><button type="submit" disabled={busy}>{tr('확인')}</button><button type="button" disabled={busy} onClick={() => setIntervalValue(null)}>{tr('취소')}</button></footer>
    </form>
  </Modal>;
  return { recoveryDialog, openRecoverySettings };
}

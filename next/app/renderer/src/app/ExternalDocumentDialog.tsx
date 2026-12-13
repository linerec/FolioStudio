import { useEffect, useRef, useState } from 'react';
import { t as tr } from '../i18n';
import type { DiskChange } from '../project';
import '../features/collab/collab.css';

export function ExternalDocumentDialog({ change, defer }: { change: DiskChange; defer(): void }) {
  const ref = useRef<HTMLDialogElement>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');
  useEffect(() => {
    const dialog = ref.current;
    dialog?.showModal();
    return () => dialog?.close();
  }, []);
  async function resolve(choice: 'keep' | 'copy' | 'import') {
    setBusy(true);
    setError('');
    try {
      const path = choice === 'copy' ? await window.folioProject.saveFolio(change.suggestedPath) : undefined;
      if (choice === 'copy' && !path) return;
      const { header } = await window.folio.request({ cmd: 'collab.document.resolveExternal', choice, path, version: change.externalVersion });
      if (!header.ok) throw new Error(header.error || tr('변경을 적용하지 못했습니다.'));
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
    } finally {
      setBusy(false);
      window.dispatchEvent(new Event('folio-shared-disk-change'));
    }
  }
  // Closing (button or Esc) defers the choice: the file on disk and the open edits stay as they are,
  // and the notice bar offers the dialog again until one of the three choices is made.
  return <dialog className="collab-dialog" ref={ref} aria-labelledby="external-document-title" onCancel={e => { e.preventDefault(); if (!busy) defer(); }}>
    <header><h2 id="external-document-title">{tr('문서가 외부에서 변경되었습니다.')}</h2>
      <button disabled={busy} onClick={defer}>{tr('닫기')}</button></header>
    {error && <p role="alert">{error}</p>}
    <fieldset disabled={busy}>
      <p>{tr('외부 버전을 버전 기록에 보관했습니다. 사용할 문서를 선택하십시오.')}</p>
      <div className="collab-actions">
        <button onClick={() => void resolve('copy')}>{tr('외부 버전을 사본으로 저장')}</button>
        <button onClick={() => void resolve('import')}>{tr('호스트 변경으로 가져오기')}</button>
        <button className="primary" onClick={() => void resolve('keep')}>{tr('현재 편집본 유지')}</button>
      </div>
    </fieldset>
  </dialog>;
}

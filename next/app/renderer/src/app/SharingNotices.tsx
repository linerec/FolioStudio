import { useEffect, useState } from 'react';
import { t as tr } from '../i18n';
import { documentDiskState, documentPath, type DiskChange, type ProjectTree } from '../project';
import { ExternalDocumentDialog } from './ExternalDocumentDialog';

export function DiskNotice({ reload }: { reload: () => void }) {
  const [change, setChange] = useState<DiskChange | null>(null);
  const [ignored, setIgnored] = useState<string | null | undefined>();
  const [deferred, setDeferred] = useState<string>();
  useEffect(() => {
    let active = true;
    let busy = false;
    let again = false;
    const check = async () => {
      if (busy) { again = true; return; }
      busy = true;
      do {
        again = false;
        try {
          const result = await documentDiskState();
          if (active) {
            setChange(result);
            if (!result) setIgnored(undefined);
            setDeferred(previous => previous === result?.externalVersion ? previous : undefined);
          }
        } catch (error) { console.error('documentDiskState', error); }
      } while (active && again);
      busy = false;
    };
    void check();
    const off = window.folio.onEvent(e => {
      if (e.event === 'document-focus' || e.event === 'external-file' || e.event === 'collab.files.changed' || e.event === 'collab.document.reloaded') void check();
    });
    window.addEventListener('focus', check);
    window.addEventListener('folio-document-saved', check);
    window.addEventListener('folio-shared-disk-change', check);
    return () => { active = false; off(); window.removeEventListener('focus', check); window.removeEventListener('folio-document-saved', check); window.removeEventListener('folio-shared-disk-change', check); };
  }, []);
  if (!change) return null;
  if (change.externalVersion) {
    if (deferred !== change.externalVersion) return <ExternalDocumentDialog key={change.externalVersion}
      change={change} defer={() => setDeferred(change.externalVersion!)}/>;
    return <div className="lock-banner disk-notice" role="status">
      <b>{tr('문서가 외부에서 변경되었습니다.')}</b>
      <button onClick={() => setDeferred(undefined)}>{tr('외부 변경 검토')}</button>
    </div>;
  }
  if (ignored === change.diskHash) return null;
  return <div className="lock-banner disk-notice" role="status" data-disk-notice>
    <b>{tr('다른 곳에서 바뀜')}</b>
    <button onClick={reload}>{tr('다시 불러오기(내 변경 버림)')}</button>
    <button onClick={() => setIgnored(change.diskHash)}>{tr('무시')}</button>
  </div>;
}

export function ProjectConflicts({ tree }: { tree: ProjectTree }) {
  const [dismissed, setDismissed] = useState('');
  const signature = JSON.stringify(tree.conflicts.map(row => row.path));
  if (!tree.conflicts.length || dismissed === signature) return null;
  return <section className="project-conflicts-notice" role="status" data-conflict-files>
    <b>{tr('동기화 충돌 사본 {0}개', {0: tree.conflicts.length})}</b>
    <ul>{tree.conflicts.map(row => <li key={row.path}><span>{row.path}</span>
      <button onClick={() => window.folio.reveal(documentPath(tree.root, row.path))}>{tr('폴더에서 보기')}</button>
    </li>)}</ul>
    <button onClick={() => setDismissed(signature)}>{tr('닫기')}</button>
  </section>;
}

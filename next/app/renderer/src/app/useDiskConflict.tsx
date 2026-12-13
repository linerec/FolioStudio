import { useCallback, useEffect, useRef, useState } from 'react';
import { t as tr } from '../i18n';
import type { DiskChange } from '../project';

type Choice = 'copy' | 'overwrite' | 'cancel';

export function useDiskConflict(documentPath?: string) {
  const [change, setChange] = useState<DiskChange | null>(null);
  const [confirming, setConfirming] = useState(false);
  const dialog = useRef<HTMLDialogElement>(null);
  const pending = useRef<((action: Choice) => void) | null>(null);
  const finish = useCallback((choice: Choice) => {
    pending.current?.(choice);
    pending.current = null;
    setChange(null);
    setConfirming(false);
  }, []);
  useEffect(() => () => finish('cancel'), [documentPath, finish]);
  useEffect(() => {
    const element = dialog.current;
    if (element) element.showModal();
    return () => element?.close();
  }, [change]);
  const choose = useCallback((details: DiskChange) => {
    if (pending.current) return Promise.resolve<Choice>('cancel');
    return new Promise<Choice>(resolve => {
      pending.current = resolve;
      setChange(details);
    });
  }, []);
  const title = confirming ? tr('바깥에서 바뀐 파일을 덮어쓸까요?') : tr('다른 곳에서 이 문서가 바뀌었습니다');
  const conflictDialog = change && <dialog ref={dialog} className="recovery-dialog" data-disk-dialog aria-label={title}
    onCancel={event => { event.preventDefault(); finish('cancel'); }}>
    <h2>{title}</h2>
    <p>{confirming ? tr('내 편집본으로 저장하면 바깥 파일의 변경이 사라집니다.') : tr('두 편집본을 모두 보관하려면 다른 이름으로 저장하세요.')}</p>
    <footer>
      <button autoFocus onClick={() => finish('cancel')}>{tr('취소')}</button>
      {confirming
        ? <button data-disk-confirm onClick={() => finish('overwrite')}>{tr('덮어쓰기')}</button>
        : <><button data-disk-overwrite onClick={() => setConfirming(true)}>{tr('덮어쓰기')}</button>
          <button data-disk-copy onClick={() => finish('copy')}>{tr('다른 이름으로 저장')}</button></>}
    </footer>
  </dialog>;
  return { choose, conflictDialog };
}

import { useEffect, useState } from 'react';
import { tr } from '../../i18n';
import { ArchiveReview } from './ArchiveReview';
import { query } from './api';
import { useCollaboration } from './session';

interface Space { space: string; count: number; assets?: number; relay: boolean; cursor?: number | null }
interface Archive { space: string | null; count: number; assets?: number; relay: boolean; cursor?: number | null; older?: Space[] }

// Late document changes for the most recently closed space and for earlier closed spaces of this project.
export function ClosedArchive() {
  const room = useCollaboration();
  const [archive, setArchive] = useState<Archive | null>(null);
  const [cursors, setCursors] = useState<Record<string, number | null>>({});
  useEffect(() => {
    let current = true;
    query<Archive | null>('archive.status').then(result => {
      if (current) setArchive(result);
    }).catch(() => {});
    return () => { current = false; };
  }, []);
  if (!archive) return null;
  const rows: Space[] = [...(archive.space ? [archive as Space] : []), ...(archive.older || [])];
  if (!rows.length) return null;
  async function collect(space: string) {
    const result = await query<Space | null>('archive.collect', { space, cursor: cursors[space] ?? 0 });
    if (!result) return;
    setCursors(old => ({ ...old, [space]: result.cursor ?? null }));
    const counts = { count: result.count, assets: result.assets };
    setArchive(old => old && (old.space === space ? { ...old, ...counts }
      : { ...old, older: old.older?.map(row => row.space === space ? { ...row, ...counts } : row) }));
    if (result.cursor == null) room.setNotice(tr('중계 서버 확인을 마쳤습니다.'));
  }
  return <section className="collab-archive"><h3>{tr('종료 후 도착한 문서 변경')}</h3>
    {rows.map((row, index) => <div key={row.space}>
      {rows.length > 1 && <h4 className="collab-subhead">{index === 0 && archive.space
        ? tr('마지막으로 종료한 공간') : tr('이전에 종료한 공간 {0}', {0: row.space.slice(0, 8)})}</h4>}
      <div className="collab-row"><span>{tr('원본과 별도로 보관된 변경 {0}건', {0: row.count})}
        {row.assets ? ' · ' + tr('변경이 사용하는 자산 파일 {0}개', {0: row.assets}) : ''}</span>
        {row.relay && !room.snapshot && <button onClick={() => void room.run(() => collect(row.space))}>{cursors[row.space] != null
          ? tr('다음 변경 확인') : tr('중계 서버에서 확인')}</button>}</div>
      {row.count > 0 && <ArchiveReview key={row.count + ':' + row.assets} space={row.space}/>}
    </div>)}
  </section>;
}

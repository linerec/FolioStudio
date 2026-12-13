import { useState } from 'react';
import { tr } from '../../i18n';
import { query } from './api';
import { useCollaboration } from './session';

interface Cleanup {
  count: number;
  bytes: number;
  token: string;
  reclaimedBytes: number;
  totalReclaimedBytes: number;
}

export function AssetCleanup() {
  const room = useCollaboration();
  const [preview, setPreview] = useState<Cleanup | null>(null);
  const [result, setResult] = useState<Cleanup | null>(null);
  return <div>
    <button onClick={() => void room.run(async () => {
      setPreview(null);
      setResult(null);
      setPreview(await query<Cleanup>('assets.cleanupPreview'));
    })}>{tr('자산 기록 정리…')}</button>
    {preview && <div role="status" className="collab-confirm">
      <h4>{tr('정리 미리보기')}</h4>
      <p>{tr('정리할 자산 {0}개 · {1}바이트', {0: preview.count, 1: preview.bytes.toLocaleString()})}</p>
      <p>{tr('누적 회수 용량 {0}바이트', {0: preview.totalReclaimedBytes.toLocaleString()})}</p>
      <div className="collab-actions">
        <button onClick={() => setPreview(null)}>{tr('취소')}</button>
        <button className="danger" disabled={!preview.count} onClick={() => void room.run(async () => {
          setPreview(null);
          setResult(await query<Cleanup>('assets.cleanup', {token: preview.token}));
        })}>{tr('자산 기록 정리')}</button>
      </div>
    </div>}
    {result && <p role="status">{tr('회수한 용량 {0}바이트', {0: result.reclaimedBytes.toLocaleString()})}</p>}
  </div>;
}

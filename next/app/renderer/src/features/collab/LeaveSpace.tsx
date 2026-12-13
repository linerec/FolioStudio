import { useState } from 'react';
import { tr } from '../../i18n';
import { query, type Status } from './api';
import { useCollaboration } from './session';

export function LeaveSpace(){
  const r=useCollaboration(),[review,setReview]=useState<number|null>(null);
  const pending=r.snapshot?.status.outgoing?.pending;
  async function leave(){
    const current=(await query<Status>('status')).outgoing?.pending;
    if(typeof current!=='number')throw new Error(tr('전송 대기 상태를 확인할 수 없습니다.'));
    if(current!==review){setReview(current);return;}
    await query('leave',{expectedPending:current});
    r.clear();r.setDialog(null);
  }
  return <section>{!!pending&&<p role="status">{tr('호스트가 수신을 확인하지 않은 변경이 {0}건 있습니다. 동기화할 때까지 작업 사본 폴더를 보관하십시오.',{0:pending})}</p>}
    {review===null?<button disabled={pending===undefined} onClick={()=>setReview(pending??null)}>{tr('공간에서 나가기…')}</button>:
    <div className="collab-confirm"><p>{tr('이 기기의 협업 연결을 종료하시겠습니까? 작업 사본은 이 기기에 보관됩니다.')}</p>
      <p>{tr('전송 대기 {0}건',{0:review})}</p>
      <div className="collab-actions"><button onClick={()=>setReview(null)}>{tr('취소')}</button>
      <button className="danger" onClick={()=>void r.run(leave)}>{tr('공간에서 나가기')}</button></div></div>}</section>;
}

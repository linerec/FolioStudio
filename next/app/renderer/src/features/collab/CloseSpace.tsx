import { useState } from 'react';
import { tr } from '../../i18n';
import { query, type Status } from './api';
import { useCollaboration } from './session';

export function CloseSpace({status}:{status:Status}) {
  const room=useCollaboration();
  const [review,setReview]=useState(false);
  const counts=status.pendingByPerson;
  if (!counts) return null;
  async function close(){
    const result=await query<{closed:boolean}>('space.close',{expectedPending:counts});
    if (result.closed) {room.clear();room.setDialog(null);}
    else {room.setNotice(tr('참여자 기기에 종료 상태를 전달하고 있습니다. 잠시 후 다시 확인하십시오.'));await room.refresh();}
  }
  if (!review) return <button onClick={()=>setReview(true)}>{tr('협업 공간 종료…')}</button>;
  return <section className="collab-confirm"><h4>{tr('공간 종료 전 전송 대기 확인')}</h4>
    {Object.entries(counts).map(([person,c])=><p key={person}><strong>{status.members?.[person]?.name}</strong>{' · '}
      {tr('확인된 전송 대기 {0}건',{0:c.pending})}
      {!!c.unknownDevices&&<> · {tr('상태를 확인할 수 없는 기기 {0}대',{0:c.unknownDevices})}</>}</p>)}
    <p>{tr('변경이 도착할 때까지 기다리거나 지금 공간을 종료할 수 있습니다.')}</p>
    <div className="collab-actions"><button onClick={()=>setReview(false)}>{tr('기다리기')}</button>
    <button className="danger" onClick={()=>void room.run(close)}>{tr('협업 공간 종료')}</button></div></section>;
}

import { useState } from 'react';
import { tr } from '../../i18n';
import type { Assignment, Presence } from './api';
import { useCollaboration } from './session';

export function otherDevice(a:Assignment,peers:Presence[]) {
  return peers.some(p=>!p.own && !p.host && p.person===a.person &&
    p.position.document===a.document && a.pages.includes(p.position.page));
}
export function OpenAssignment({id,assignment:a}:{id:string;assignment:Assignment}) {
  const room=useCollaboration(),[warning,setWarning]=useState(false);
  async function open(confirmed:boolean){
    if(!confirmed && otherDevice(a,room.snapshot?.positions||[])){setWarning(true);return;}
    setWarning(false);
    await room.openAssignment(id,a);
  }
  return <><button onClick={()=>void room.run(()=>open(false))}>{tr('작업 사본 열기')}</button>
    {warning&&<div role="alert" className="collab-confirm"><p>{tr('다른 기기에서 이 할당을 열고 있습니다. 같은 개체를 편집하면 호스트의 충돌 검토가 필요할 수 있습니다.')}</p>
      <div className="collab-actions"><button onClick={()=>setWarning(false)}>{tr('취소')}</button>
      <button className="primary" onClick={()=>void room.run(()=>open(true))}>{tr('이 기기에서 열기')}</button></div></div>}</>;
}

import { useState } from 'react';
import { tr } from '../../i18n';
import { query } from './api';
import { useCollaboration } from './session';

export function RemoveCopy({document}:{document:string}) {
  const r=useCollaboration();
  const [confirm,setConfirm]=useState(false);
  const enabled=!r.busy && r.view.document!==document && r.snapshot?.status.outgoing?.pending===0;
  if(!confirm)return <button disabled={!enabled} onClick={()=>setConfirm(true)}>{tr('작업 사본 삭제…')}</button>;
  return <section className="collab-confirm">
    <p>{tr('이 기기에서 이 문서의 작업 사본 폴더와 그 안의 파일을 모두 삭제하시겠습니까? 호스트의 문서는 유지되며 할당이 유효하면 다시 받을 수 있습니다.')}</p>
    <div className="collab-actions"><button onClick={()=>setConfirm(false)}>{tr('취소')}</button>
    <button className="danger" disabled={!enabled} onClick={()=>void r.run(async()=>{
      await query('workingCopy.remove',{document,expectedPending:0,confirm:true});
      setConfirm(false);r.setNotice(tr('이 기기의 작업 사본을 삭제했습니다.'));
    })}>{tr('작업 사본 삭제')}</button></div>
  </section>;
}

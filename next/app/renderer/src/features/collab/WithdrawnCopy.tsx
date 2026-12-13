import { useState } from 'react';
import { tr } from '../../i18n';
import { query } from './api';
import { useCollaboration } from './session';

type LocalEdit = {object:string; action:"created"|"modified"|"deleted"; base?:string; xml?:string};
export function WithdrawnCopy({document}:{document:string}) {
  const room=useCollaboration(), [rows,setRows]=useState<LocalEdit[]>();
  return <section><div className="collab-row"><button onClick={()=>void room.run(async()=>{
    const result=await query<{changes:LocalEdit[]}>('workingCopy.localEdits',{document});
    setRows(result.changes);
  })}>{tr('내 변경 내보내기…')}</button>
  {rows && rows.length>0 && <button onClick={()=>void room.run(async()=>{
    await window.folio.saveText('changes.json', JSON.stringify({document,changes:rows},null,2));
  })}>{tr('전체 변경 목록 저장…')}</button>}</div>
  {rows?.length===0&&<p role="status">{tr('내보낼 개체 변경이 없습니다.')}</p>}
  {rows?.filter(row=>typeof row.xml==="string").map(row=><p key={row.object}><button onClick={()=>void room.run(async()=>{
    await window.folio.saveText(row.object.replace(/[^a-zA-Z0-9_-]/g,'_')+'.xml',row.xml!);
  })}>{tr('개체 {0} 저장…',{0:row.object})}</button></p>)}</section>;
}

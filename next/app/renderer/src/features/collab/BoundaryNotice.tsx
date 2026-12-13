import { useEffect, useState } from 'react';
import { tr } from '../../i18n';
import { keepReasonText, keptLabel, query, type KeptThread } from './api';

import { useCollaboration } from './session';

interface Boundary {object:string;ownerPage:string;pages:string[]}
interface Preview {
  document:string; boundaries:Boundary[]; links:{frame:string;next:string}[];
  connectedPages:string[]; canInclude:boolean;
  /** 16-23: whether the threads can stay linked, the paragraph ranges that would be assigned, or why not. */
  canKeep?:boolean; kept?:KeptThread[]; keepReason?:string|null;
}
export function BoundaryNotice({selected,pages,onReady,include,keep}:{
  selected:string[]; pages:{id:string;name:string}[]; onReady(value:boolean):void; include(ids:string[]):void;
  keep(value:boolean):void;
}) {
  const room=useCollaboration(), doc=room.view.document;
  const [preview,setPreview]=useState<Preview>(), [error,setError]=useState('');
  const [confirm,setConfirm]=useState(false), [revision,reload]=useState(0), [kept,setKept]=useState(false);
  useEffect(()=>{
    let current=true;
    setPreview(undefined);setConfirm(false);setError('');onReady(false);keep(false);setKept(false);
    if(selected.length)void query<Preview>('assignmentPreview',{pages:selected}).then(result=>{
      if(current && result.document===doc){setPreview(result);onReady(!result.links.length);}
    }).catch(e=>{if(current)setError(String(e));});
    return ()=>{current=false;};
  },[selected,doc,onReady,keep,revision]);
  if(error)return <p role="alert">{error}</p>;
  if(!preview)return null;
  const rows=preview.boundaries;
  const label=(id:string)=>pages.find(p=>p.id===id)?.name||id;
  return <section aria-live="polite">
    {!!rows.length && <>
    <b>{tr('할당 경계에 걸친 개체 {0}개',{0:rows.length})}</b>
    <p>{tr('개체는 더 많이 겹친 페이지에 속합니다. 겹친 면적이 같으면 앞 페이지에 속합니다.')}</p>
    <ul>{rows.map(row=><li key={row.object}>{tr('개체 {0} · 소속 페이지 {1}',{0:row.object,1:label(row.ownerPage)})}</li>)}</ul>
    </>}
    {!!preview.links.length && <fieldset>
      <legend>{tr('할당 경계를 넘어 연결된 텍스트')}</legend>
      <div className="collab-row"><button type="button" disabled={!preview.canInclude} onClick={()=>include(preview.connectedPages)}>{tr('연결된 페이지 포함')}</button>
      <button type="button" onClick={()=>setConfirm(true)}>{tr('텍스트 연결 끊기…')}</button>
      <button type="button" aria-pressed={kept} disabled={!preview.canKeep} onClick={()=>{setKept(true);setConfirm(false);keep(true);onReady(true);}}>{tr('연결 유지(넘침으로 표시)')}</button></div>
      <p>{tr('할당 범위 밖의 본문을 공유하려면 연결된 페이지를 포함하십시오.')}</p>
      {!!preview.keepReason && <p role="note">{keepReasonText(preview.keepReason)}</p>}
      {kept && <p role="status">{tr('이어진 글은 연결을 유지한 채 할당합니다. 할당 프레임을 넘친 글은 넘침으로 표시됩니다.')}
        {(preview.kept||[]).map(k=><span key={k.story}> {keptLabel(k)}</span>)}</p>}
      {confirm && <div className="collab-confirm"><p>{tr('원본 문서의 연결을 끊으면 본문 전체가 연결 시작 부분에 남고 이후 프레임은 비워집니다. 계속하시겠습니까?')}</p>
        <div className="collab-actions"><button type="button" onClick={()=>setConfirm(false)}>{tr('취소')}</button>
        <button type="button" className="danger" disabled={room.busy} onClick={()=>void room.run(async()=>{
          await room.view.splitThreads(preview.document,preview.links);reload(n=>n+1);
        })}>{tr('텍스트 연결 끊기')}</button></div></div>}
    </fieldset>}
  </section>;
}

import { pageImage as image } from './pageImage';
import { useEffect, useState } from 'react';
import { objectLabels, formatObject } from '../../ui/objectLabels';
import { tr } from '../../i18n';
import { engine, query } from './api';
import { CompareView, type Comparison } from './CompareView';
import { useCollaboration } from './session';
type Page={id:string;index:number;width:number;height:number};
type Diff={change:{id:string;kind:string;pages:string[]};words:{removed:string[];inserted:string[]}[]};
async function comparison(name:string,page:string) {
  const versions=await engine<{id:string;name:string}[]>('history.list',{},'versions');
  const version=versions.find(v=>v.name===name)?.id;
  if(!version)throw Error(tr('이 제출의 버전 기록을 찾을 수 없습니다.'));
  const {header}=await window.folio.request({cmd:'history.preview',version});
  if(!header.ok)throw Error(header.error);
  try {
    const before=(header.pages as Page[]).find(p=>p.id===page);
    const current=await engine<{pages:Page[]}>('info',{},'document');
    const after=current.pages.find(p=>p.id===page);
    const [left,right,diff]=await Promise.all([before&&image(before,header.previewSession),after&&image(after),engine<Diff[]>('history.compare',{before:version,after:'current'},'changes')]);
    const changes=diff.filter(d=>!d.change.pages.length||d.change.pages.includes(page));
    const ids=changes.map(d=>d.change.id);
    const [currentNames,submittedNames]=await Promise.all([objectLabels(ids),objectLabels(ids,header.previewSession)]);
    return {left:{label:tr('제출 버전'),image:left},right:{label:tr('현재 버전'),image:right},
      changes:changes.map(d=>({name:formatObject(currentNames[d.change.id]||submittedNames[d.change.id]),before:d.words.map(w=>w.removed.join(' ')).join(' '),after:d.words.map(w=>w.inserted.join(' ')).join(' ')}))};
  } finally {await engine('history.closePreview',{previewSession:header.previewSession});}
}
export function Review() {
  const r=useCollaboration(),data=r.snapshot;
  const entries=Object.entries(data?.submissions||{}).filter(([,s])=>data?.assignments[s.assignment]?.document===r.view.document).sort((a,b)=>b[1].number-a[1].number);
  const [id,setId]=useState(''), [page,setPage]=useState(''), [compare,setCompare]=useState<Comparison|null>(null),[error,setError]=useState('');
  const entry=entries.find(([k])=>k===id)||entries[0], submission=entry?.[1], a=data?.assignments[submission?.assignment];
  const [note,setNote]=useState('');
  useEffect(()=>setNote(''),[entry?.[0]]);
  const pageId=a?.pages.includes(page)?page:a?.pages[0];
  useEffect(()=>{let live=true;setCompare(null);setError('');if(entry&&pageId)void comparison(entry[0],pageId).then(c=>{if(live)setCompare(c);}).catch(e=>{if(live)setError(String(e));});return ()=>{live=false;};},[entry?.[0],pageId]);
  const action=(cmd:string,fields:Record<string,unknown>)=>r.run(async()=>{await query(cmd,fields);await r.refresh();});
  const canReview=a?.phase==='Submitted' && entries.find(([,s])=>s.assignment===submission?.assignment)?.[0]===entry?.[0];
  return <><button disabled={!r.view.selection.length} onClick={()=>void action('lock',{scope:'objects',objects:r.view.selection})}>{tr('선택한 개체 잠금')}</button>
    {entry&&a?<><div className="collab-row"><select aria-label={tr('제출 버전')} value={entry[0]} onChange={e=>setId(e.target.value)}>{entries.map(([k,s])=><option key={k} value={k}>{data?.status.members?.[data.assignments[s.assignment].person]?.name} · {tr('제출 {0}',{0:s.number})}</option>)}</select>
    <select aria-label={tr('페이지')} value={pageId} onChange={e=>setPage(e.target.value)}>{a.pages.map(k=><option key={k} value={k}>{r.view.pages.find(p=>p.id===k)?.name||k}</option>)}</select></div>
    {compare?<CompareView {...compare}/>:<p role="status">{error||tr('미리보기를 불러오는 중…')}</p>}
    {a.edited_since_submission&&<p>{tr('제출 후 수정됨')}</p>}
    {canReview && <label>{tr('수정 요청 내용')}<textarea maxLength={4000} value={note} onChange={e=>setNote(e.target.value)}/></label>}
    <div className="collab-row"><button disabled={!canReview||a.edited_since_submission} onClick={()=>void action('lock',{scope:'assignment',assignment:submission.assignment})}>{tr('승인 및 잠금')}</button>
    <button disabled={!canReview} onClick={()=>void action('review.requestChanges',{assignment:submission.assignment,page:pageId,note:note.trim()})}>{tr('수정 요청')}</button></div></>:<p>{tr('이 문서에 제출된 버전이 없습니다.')}</p>}</>;
}

import { useEffect, useState } from 'react';
import { formatObject, useObjectLabels } from '../../ui/objectLabels';
import { tr } from '../../i18n';
import { query, type Preview } from './api';
import { showCollab, useCollaboration } from './session';
import { CompareView, type Comparison } from './CompareView';

export function compare(p:Preview,label:string):Comparison {
  const image=(page?:{png:string})=>page?.png?'data:image/png;base64,'+page.png:undefined;
  const {base,left,right,words,changes}=p.comparison || {base:p.base,left:p.host||'',right:p.incoming,words:[],changes:[]};
  return {
    left:{label:tr('호스트 버전'),image:image(p.hostPage),text:left},
    right:{label:tr('참여자 버전'),image:image(p.incomingPage),text:right},
    base:{label:tr('공통 원본'),image:image(p.basePage),text:base},
    words, changes:left===right?changes:[...changes,{name:label,before:left,after:right}],
  };
}
function useDocumentConflicts() {
  const room=useCollaboration();
  const rows=Object.entries(room.snapshot?.conflicts||{}).filter(([,c])=>c.document===room.view.document);
  const labels=useObjectLabels(rows.map(([,c])=>c.object),room.view.document,room.snapshot?.status.historyHeads?.[room.view.document]?.[0]);
  return rows.map(([id,c])=>[id,c,formatObject(labels[c.object],c.kind==='DeletedPage'?tr('삭제된 페이지의 개체'):c.choices?.includes('RestoreAndAccept')?tr('삭제된 개체'):undefined)] as const);
}
export function ConflictPanel() {
  const rows=useDocumentConflicts();
  return <section className="collab-panel collab-conflict-panel">{rows.length?
    rows.map(([id,,label])=><p key={id}><button onClick={()=>showCollab('conflicts',id)}>{tr('{0} 비교',{0:label})}</button></p>):
    <p>{tr('이 문서에 해결할 충돌이 없습니다.')}</p>}</section>;
}
export function Conflicts() {
  const r=useCollaboration(),rows=useDocumentConflicts();
  const [checked,setChecked]=useState<string[]>([]), [focus,setFocus]=useState(r.dialog?.id||''),[preview,setPreview]=useState<Comparison|null>(null),[error,setError]=useState('');
  const key=rows.find(([id])=>id===focus)?.[0]||rows[0]?.[0];
  const label=rows.find(([id])=>id===key)?.[2]||tr('개체');
  useEffect(()=>{let live=true;setPreview(null);setError('');
    if(key)void query<Preview>('conflict.preview',{conflict:key}).then(p=>{if(live)setPreview(compare(p,label));}).catch(e=>{if(live)setError(String(e));});
    return ()=>{live=false;};
  },[key,label]);
  const targets=checked.length?rows.map(([id])=>id).filter(id=>checked.includes(id)):key?[key]:[];
  const forConflict=(id:string,choice:string)=>choice==='AcceptIncoming' && r.snapshot?.conflicts[id]?.choices?.includes('RestoreAndAccept')?'RestoreAndAccept':choice;
  const available=(choice:string)=>targets.length>0&&targets.every(id=>r.snapshot?.conflicts[id]?.choices?.includes(forConflict(id,choice)));
  const resolve=(choice:string)=>r.run(async()=>{
    try {for(const conflict of targets){await query('conflict.resolve',{conflict,choice:forConflict(conflict,choice)});setChecked(ids=>ids.filter(id=>id!==conflict));}}
    finally {await r.refresh();}
  });
  return <>{rows.length?<><div className="collab-row"><label><input type="checkbox" checked={checked.length===rows.length} onChange={e=>setChecked(e.target.checked?rows.map(([id])=>id):[])}/>{tr('모두 선택')}</label></div>
    <div className="collab-conflicts">{rows.map(([id,c,label])=><div className="collab-row" key={id}><input aria-label={tr('개체 {0} 선택',{0:label})} type="checkbox" checked={checked.includes(id)} onChange={e=>setChecked(e.target.checked?[...checked,id]:checked.filter(k=>k!==id))}/><button data-object={c.object} aria-pressed={id===key} onClick={()=>setFocus(id)}>{label}</button></div>)}</div>
    {preview?<CompareView {...preview}/>:<p role="status">{error||tr('미리보기를 불러오는 중…')}</p>}
    {targets.some(id=>r.snapshot?.conflicts[id]?.held==='assignmentChanged')?<p role="note">{tr('할당이 해제되었거나 다른 사람에게 넘어갔거나 참여자가 나가서 배치 명령을 자동으로 적용하지 않습니다. 제출은 검토용으로 남아 있습니다.')}</p>:null}
    <div className="collab-row"><button disabled={!available('KeepHost')} onClick={()=>void resolve('KeepHost')}>{tr('호스트 버전 유지')}</button><button disabled={!available('AcceptIncoming')} onClick={()=>void resolve('AcceptIncoming')}>{targets.length && targets.every(id=>r.snapshot?.conflicts[id]?.kind==='DeletedPage')?tr('페이지 복원 및 변경 적용'):tr('참여자 버전 적용')}</button><button disabled={!available('KeepBoth')} onClick={()=>void resolve('KeepBoth')}>{tr('두 버전 모두 보존')}</button>{targets.some(id=>r.snapshot?.conflicts[id]?.choices?.includes('RestoreBase'))?<button disabled={!available('RestoreBase')} onClick={()=>void resolve('RestoreBase')}>{tr('기준 페이지만 복원')}</button>:null}<button onClick={()=>r.setDialog(null)}>{tr('나중에 결정')}</button></div></>:<p>{tr('이 문서에 해결할 충돌이 없습니다.')}</p>}</>;
}

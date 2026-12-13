import { useState } from 'react';
import { tr } from '../../i18n';
import { permissionLabel, query, type Assignment } from './api';
import { useCollaboration } from './session';
import { BoundaryNotice } from './BoundaryNotice';
import { DateTimeField } from './DateTimeField';

export function Assign() {
  const r = useCollaboration(), members=Object.entries(r.snapshot?.status.members || {});
  const [person,setPerson]=useState(members[0]?.[0] || ''), [permission,setPermission]=useState<Assignment['permission']>('Text');
  const [selected,setSelected]=useState<string[]>([r.dialog?.id || r.view.pages[r.view.current]?.id].filter(Boolean));
  const [references,setReferences]=useState<string[]>([]), [due,setDue]=useState('');
  const [ready,setReady]=useState(false), [keep,setKeep]=useState(false);
  const pick = (values:string[],id:string) => values.includes(id) ? values.filter(x=>x!==id) : [...values,id];
  return <form onSubmit={e=>{e.preventDefault();void r.run(async()=>{
    await query('assign',{person,pages:selected,expectedDocument:r.view.document,completeThreads:true,keepThreads:keep,referencePages:references,permission,deadline:due?Math.floor(new Date(due).getTime()/1000):null});
    await r.refresh();r.setDialog(null);r.view.overview();
  });}}><label>{tr('참여자')}<select value={person} onChange={e=>setPerson(e.target.value)}>{members.map(([k,m])=><option key={k} value={k}>{m.name}</option>)}</select></label>
  <label>{tr('편집 권한')}<select value={permission} onChange={e=>setPermission(e.target.value as Assignment['permission'])}>{(['Text','TextImages','Layout'] as const).map(p=><option value={p} key={p}>{permissionLabel(p)}</option>)}</select></label>
  <DateTimeField label={tr('마감일')} value={due} onChange={setDue}/>
  <table><thead><tr><th>{tr('페이지')}</th><th>{tr('할당')}</th><th>{tr('참조 페이지(읽기 전용)')}</th></tr></thead><tbody>{r.view.pages.map(p=><tr key={p.id}><td>{p.name}</td>
    <td><input aria-label={tr('{0}페이지 할당',{0:p.name})} type="checkbox" checked={selected.includes(p.id)} disabled={references.includes(p.id)} onChange={()=>setSelected(pick(selected,p.id))}/></td>
    <td><input aria-label={tr('{0}페이지 참조',{0:p.name})} type="checkbox" checked={references.includes(p.id)} disabled={selected.includes(p.id)} onChange={()=>setReferences(pick(references,p.id))}/></td></tr>)}</tbody></table>
  <BoundaryNotice selected={selected} pages={r.view.pages} onReady={setReady} keep={setKeep} include={ids=>{
    setSelected(ids);setReferences(old=>old.filter(id=>!ids.includes(id)));
  }}/>
  <div className="collab-actions"><button className="primary" disabled={!ready||!person||!selected.length}>{tr('할당하기')}</button></div></form>;
}
export function Submit() {
  const r=useCollaboration(), assignment=r.dialog?.id || '', a=r.snapshot?.assignments[assignment];
  const [memo,setMemo]=useState('');
  if(!a)return null;
  return <form onSubmit={e=>{e.preventDefault();void r.run(async()=>{
    const result=await query<{queued?:boolean}>('submit',{document:a.document,assignment,memo});
    await r.refresh();r.setDialog(null);r.setNotice(result.queued?tr('제출 요청이 전송 대기 중입니다.'):tr('검토를 위해 제출했습니다.'));
  });}}><p>{tr('할당된 페이지의 현재 변경 사항을 검토용으로 제출합니다.')}</p>
    <label>{tr('제출 메모')}<textarea value={memo} onChange={e=>setMemo(e.target.value)}/></label><div className="collab-actions"><button className="primary">{tr('제출 확인')}</button></div></form>;
}

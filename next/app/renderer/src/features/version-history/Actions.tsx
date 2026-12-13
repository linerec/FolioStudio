import { useRef, useState } from 'react';
import { tr } from '../../i18n';
import type { EditResult } from '../../engine';
import { query } from '../collab/api';
import { history, type Fields, type Page, type Version } from './model';
import type { PreviewAction } from './Preview';

export const actionTitles=()=>({exportExternal:tr('외부 버전 원본 저장'),restore:tr('이 버전 복원'),copy:tr('사본으로 저장'),name:tr('버전 이름 지정'),release:tr('출고 버전 만들기'),reexport:tr('다시 내보내기')});
export interface DetailTarget {change:string;id:string;story:boolean}
interface Props{
  action:PreviewAction;version?:Version;detail?:DetailTarget;pages:Page[];selected:string[];stories:string[];assignments:string[];initialPage?:string;
  applied:(r:EditResult)=>void;done:(message:string)=>void;busy:(b:boolean)=>void;
}
export function Actions({action,version,detail,pages,selected,stories,assignments,initialPage,applied,done,busy}:Props){
  const [scope,setScope]=useState(detail?(detail.story?'story':'objects'):initialPage?'pages':selected.length?'objects':'document');
  const [ids,setIds]=useState<string[]>(initialPage?[initialPage]:[]),[story,setStory]=useState(detail?.id||stories[0]||'');
  const [assignment,setAssignment]=useState(assignments[0]||''),[missing,setMissing]=useState('skip'),[side,setSide]=useState('before');
  const [name,setName]=useState(action==='name'?version?.name||'':''),[note,setNote]=useState(action==='name'?version?.note||'':'');
  const [path,setPath]=useState(action==='exportExternal'?`external-${version?.sequence}.folio`:''),[output,setOutput]=useState('pdf');
  const [lock,setLock]=useState<{ids:string[];fields:Fields}>(),[error,setError]=useState(''),[working,setWorking]=useState(false);
  const [report,setReport]=useState<{identical:boolean;differentFiles:string[];reasons:string[]}>();
  const pending=useRef(false);
  const options=[['document',tr('문서 전체')],['pages',tr('선택한 페이지')],['assignment',tr('할당')],['objects',tr('선택한 개체')],['story',tr('글 흐름')]];
  const objectIds=detail?[detail.id]:selected;
  const valid=action==='exportExternal'?!!path.trim():action==='name'?!!name.trim():action==='restore'?({document:true,pages:ids.length>0,assignment:!!assignment,objects:!!objectIds.length,story:!!story} as Record<string,boolean>)[scope]:true;
  async function submit(){
    if(pending.current||!valid)return;
    pending.current=true;setWorking(true);busy(true);setError('');
    const origin=detail?{change:detail.change,side}:version?{version:version.id}:{};
    const fields=lock?.fields||{...origin,scope,pages:ids,assignment,objects:objectIds,story,missingPages:missing};
    try{
      if(action==='restore'){
        const r=await history<{changed:boolean;edit?:EditResult}>('restore',{...fields,confirmLocked:!!lock});
        if(r.edit)applied(r.edit);done(r.changed?tr('복원했습니다.'):tr('현재 버전과 같습니다.'));
      }else if(action==='exportExternal'){
        const r=await query<{path:string}>('document.resolveExternal',{...origin,choice:'export',path:path.trim()});done(tr('사본을 저장했습니다. {0}',{0:r.path}));
      }else if(action==='copy'){
        const r=await history<{path:string}>('saveAsCopy',{...origin,path:path.trim()||undefined});done(tr('사본을 저장했습니다. {0}',{0:r.path}));
      }else if(action==='reexport'){
        setReport(await history('reexport',origin));
      }else{
        await history(action,{...origin,name:name.trim(),note:note.trim(),output});done(action==='name'?tr('버전 이름을 저장했습니다.'):tr('출고 버전을 만들었습니다.'));
      }
    }catch(e){
      const err=e as Error&{reply?:{code?:string;locked:string[]}};
      if(err.reply?.code==='locked')setLock({ids:err.reply.locked,fields});else setError(err.message);
    }finally{pending.current=false;setWorking(false);busy(false);}
  }
  const reasons:Record<string,string>={assets:tr('연결된 자산'),fonts:tr('글꼴'),engineVersion:tr('엔진 버전'),packageReport:tr('패키지 보고서'),undetermined:tr('원인 미확인')};
  return <form onSubmit={e=>{e.preventDefault();void submit();}}>
    <fieldset disabled={working||!!lock||!!report}>
    {action==='restore'&&<><label>{tr('복원 범위')} <select value={scope} disabled={!!detail} onChange={e=>setScope(e.target.value)}>{options.map(([v,label])=><option key={v} value={v}>{label}</option>)}</select></label>
      {scope==='pages'&&pages.map(p=><label key={p.id}><input type="checkbox" checked={ids.includes(p.id)} onChange={e=>setIds(e.target.checked?[...ids,p.id]:ids.filter(i=>i!==p.id))}/>{p.name}</label>)}
      {(scope==='assignment'||scope==='pages')&&<label>{tr('현재 문서에 없는 페이지')} <select value={missing} onChange={e=>setMissing(e.target.value)}><option value="skip">{tr('건너뛰기')}</option><option value="recreate">{tr('다시 만들기')}</option></select></label>}
      {scope==='assignment'&&<select aria-label={tr('할당')} value={assignment} onChange={e=>setAssignment(e.target.value)}>{assignments.map(a=><option key={a}>{a}</option>)}</select>}
      {scope==='objects'&&<p>{objectIds.join(', ')||tr('선택한 개체가 없습니다.')}</p>}
      {scope==='story'&&<label>{tr('글 흐름 ID')}<input list="vh-stories" readOnly={!!detail} value={story} onChange={e=>setStory(e.target.value)}/><datalist id="vh-stories">{stories.map(s=><option key={s} value={s}/>)}</datalist></label>}
      {detail&&<label>{tr('복원 시점')} <select value={side} onChange={e=>setSide(e.target.value)}><option value="before">{tr('변경 전')}</option><option value="after">{tr('변경 후')}</option></select></label>}</>}
    {(action==='name'||action==='release')&&<><label>{tr('이름')}<input value={name} onChange={e=>setName(e.target.value)}/></label><label>{tr('메모')}<textarea value={note} onChange={e=>setNote(e.target.value)}/></label></>}
    {action==='release'&&<label>{tr('출력 형식')} <select value={output} onChange={e=>setOutput(e.target.value)}><option value="pdf">PDF</option><option value="package">{tr('패키지')}</option></select></label>}
    {(action==='copy'||action==='exportExternal')&&<label>{tr('프로젝트 내 사본 경로 (.folio)')}<input placeholder={tr('자동 이름')} value={path} onChange={e=>setPath(e.target.value)}/></label>}
    {action==='reexport'&&<p>{tr('출고 버전의 설정으로 다시 내보내고 파일을 비교합니다.')}</p>}</fieldset>
    {lock&&<div role="alert"><p>{tr('잠긴 항목 {0}개도 복원하시겠습니까?',{0:lock.ids.length})}</p><p>{lock.ids.join(', ')}</p><button type="button" onClick={()=>setLock(undefined)}>{tr('범위 다시 선택')}</button></div>}
    {error&&<p role="alert">{error}</p>}{report?<div role="status"><strong>{report.identical?tr('출고 파일과 일치합니다.'):tr('출고 파일과 차이가 있습니다.')}</strong>
      <ul>{[...report.differentFiles,...report.reasons.map(r=>reasons[r]||r)].map((s,i)=><li key={i}>{s}</li>)}</ul></div>:<button type="submit" disabled={!valid||working}>{working?tr('처리 중…'):lock?tr('잠긴 항목 포함 복원'):actionTitles()[action]}</button>}</form>;
}

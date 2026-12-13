import { sharedVersionName } from './model';
import { DateField } from './DateField';
import { useEffect, useState } from 'react';
import { tr, useLanguage } from '../../i18n';
import type { EditResult } from '../../engine';
import { useCollaboration } from '../collab/session';
import { useChannelsState } from '../collab/chat/state';
import { dateLimit, history, kindLabels, placed, type Placement, type Page, type Scope, type Version } from './model';
import { Timeline } from './Timeline';
import { useHostArchive } from './hostArchive';
import { formatObject, useObjectLabels } from '../../ui/objectLabels';
import { Journal } from './Journal';
import { Dialog } from './Dialog';
import { Preview, type PreviewAction } from './Preview';
import { Actions, actionTitles, type DetailTarget } from './Actions';
import { Maintenance } from './Maintenance';
import { Activity } from './Activity';
import './history.css';

interface Props{
  document:string;dirty:boolean;pages:Page[];selection:string[];stories:string[];scope?:Scope;resetScope:()=>void;
  writable:boolean;applied:(r:EditResult)=>void;go:(object:string,page:string,kind:string,allowed?:string[])=>void;showChat:()=>void;
}
export function VersionHistory(props:Props){
  const collab=useCollaboration(),chat=useChannelsState(),lang=useLanguage();
  const [rows,setRows]=useState<Version[]>([]),[participant,setParticipant]=useState<boolean>(),[revision,setRevision]=useState(0);
  const [units,setUnits]=useState<Record<string,Placement[]>>({});
  const [author,setAuthor]=useState(''),[page,setPage]=useState(''),[assignment,setAssignment]=useState(''),[kind,setKind]=useState(''),[named,setNamed]=useState(false);
  const [from,setFrom]=useState(''),[to,setTo]=useState(''),[journal,setJournal]=useState(false);
  const [mode,setMode]=useState<'preview'|'cleanup'|'verify'|'activity'|PreviewAction>(),[selected,setSelected]=useState(''),[detail,setDetail]=useState<DetailTarget>();
  const [historicalPages,setHistoricalPages]=useState<Page[]>([]);
  const [busy,setBusy]=useState(false),[error,setError]=useState(''),[notice,setNotice]=useState('');
  const scope=props.scope?.document===props.document?props.scope:undefined;
  const target=scope?.object||scope?.page;
  const labels=useObjectLabels(target?[target]:[],props.document);
  const assignments=Object.entries((participant?collab.snapshot?.status.assignments:collab.snapshot?.assignments)||{}).filter(([,a])=>a.document===props.document&&a.phase!=='Revoked');
  const allowed=participant?[...new Set(assignments.flatMap(([,a])=>a.pages))]:undefined;
  const visiblePages=props.pages.filter(p=>!allowed||allowed.includes(p.id));
  const members=collab.snapshot?.status.members||{}, colors=Object.fromEntries(Object.entries(members).flatMap(([k,m])=>[[k,m.color],[m.name,m.color]]));
  useEffect(()=>{let live=true;setError('');
    async function read(){
      const reply=await history<{versions:Version[];participant:boolean;scopeObjects?:Record<string,Placement[]>}>('list',{scopeObjects:true});
      const scoped=scope?.object?await history<{entries:{Version?:string}[]}>('objectHistory',{object:scope.object}):undefined;
      if(live){setUnits(reply.scopeObjects||{});setRows(scoped?reply.versions.filter(v=>scoped.entries.some(e=>e.Version===v.id)):reply.versions);setParticipant(reply.participant);}
    }
    void read().catch(e=>{if(live){setRows([]);setParticipant(undefined);setError(e.message);}});return ()=>{live=false;};
  },[revision,scope?.object,props.document,props.dirty]);
  useEffect(()=>{setPage(scope?.page||'');setAuthor('');setAssignment('');setFrom('');setTo('');setKind('');setNamed(false);
    setJournal(!!scope?.object);setSelected(scope?.version||'');setMode(scope?.version?'preview':undefined);
  },[scope]);
  const grants=participant?collab.snapshot?.status.objectPages?.[props.document]:undefined;
  const status=collab.snapshot?.status;
  const archiveScope=participant && !scope?.object?status?.historyScopes?.[props.document]:undefined;
  const archive=useHostArchive(props.document,archiveScope,!!status?.connected,status?.historyHeads?.[props.document]?.[1],revision);
  const permitted=[...(archive?.versions||[]),...rows].flatMap(v=>{
    if(!allowed)return [v];
    const changes=units[v.id]||[];
    const groups=changes.length?changes.map(c=>placed(c,grants).pages):[v.pages];
    if(groups.some(ids=>!ids.length||ids.some(id=>!allowed.includes(id))))return [];
    return [{...v,pages:[...new Set(groups.flat())]}];
  }).sort((a,b)=>b.utc_seconds-a.utc_seconds || b.sequence-a.sequence);
  const v=permitted.find(v=>v.id===selected);
  const between={from:dateLimit(from),to:dateLimit(to,true),author};
  const assigned=assignments.find(([id])=>id===assignment)?.[1].pages;
  const detailPages=page?[page].filter(p=>(!allowed||allowed.includes(p))&&(!assigned||assigned.includes(p))):assigned||allowed;
  const filtered=permitted.filter(v=>(!author||v.authors.includes(author))&&(!page||v.pages.includes(page))&&(!assignment||v.pages.some(p=>assigned?.includes(p)))&&(!kind||v.kind===kind)&&(!named||v.kind==='Named')&&
    (between.from===undefined||v.utc_seconds>=between.from)&&(between.to===undefined||v.utc_seconds<=between.to));
  const reload=()=>setRevision(r=>r+1);
  const clear=()=>{setMode(undefined);setSelected('');setDetail(undefined);};
  const open=(v:Version)=>{setNotice('');setDetail(undefined);setSelected(v.id);setMode('preview');};
  const admin=participant===false;
  const dm=chat?.rooms.find(r=>r.self!==r.host&&r.members.length===2&&r.members.includes(r.host)&&!r.closed&&!r.restricted?.includes(r.self));
  const head=participant&&allowed?.length?collab.snapshot?.status.historyHeads?.[props.document]:undefined;
  const restoreRequest=(id?:string)=>id&&dm&&chat?()=>{chat.setRestoreDraft({room:dm.room,text:tr('이 버전의 복원을 요청합니다. {0}',{0:'folio-version:'+props.document+':'+id})});chat.selectRoom(dm.room);chat.setTeam(true);clear();props.showChat();}:undefined;
  const showHead=head && (status?.connected || archive?.versions.some(v=>v.id===head[1]));
  const request=restoreRequest(head?.[1]);
  const select=(label:string,value:string,set:(v:string)=>void,options:[string,string][]) => <label>{label}<select value={value} onChange={e=>set(e.target.value)}><option value="">{tr('전체')}</option>{options.map(([id,name])=><option key={id} value={id}>{name}</option>)}</select></label>;
  const previewTitle=v?.host?sharedVersionName(v.sequence):v?tr('버전 미리보기: {0} · {1}',{0:new Date(v.utc_seconds*1000).toLocaleString(lang),1:v.authors.join(', ')}):tr('버전 미리보기');
  const titles={...actionTitles(),cleanup:tr('버전 기록 정리'),verify:tr('버전 기록 검사'),activity:tr('활동 로그'),preview:previewTitle};
  const safeMode=mode&&(admin||(mode==='preview'&&v))?mode:undefined;
  const choice=(action:PreviewAction,oldPages:Page[]=[])=>{setHistoricalPages(oldPages);setMode(action);setNotice('');};
  return <div className="vh-panel"><div className="vh-bar"><button onClick={reload}>{tr('새로 고침')}</button>
    {admin&&<><button disabled={!props.writable} onClick={()=>{setSelected('');choice('name');}}>{tr('버전 이름 지정')}</button><button disabled={!props.writable} onClick={()=>{setSelected('');choice('release');}}>{titles.release}</button></>}</div>
    {showHead&&head&&<div className="vh-bar"><span>{sharedVersionName(head[0])}</span><button disabled={!request} onClick={request}>{tr('채팅으로 복원 요청')}</button></div>}
    {participant && allowed?.length && status?.connected===false?<p role="status">{tr('받아 둔 호스트 버전만 표시합니다. 이전 버전은 호스트가 다시 연결되면 받을 수 있습니다.')}</p>:null}
    {archive?.error&&<p role="alert">{archive.error}</p>}
    {target&&<p>{formatObject(labels[target],scope?.page&&!scope?.object?tr('페이지'):undefined)} <button onClick={props.resetScope}>{tr('문서 전체')}</button></p>}
    <details className="vh-filterbox"><summary>{tr('필터')}</summary><div className="vh-filters">
      {select(tr('작성자'),author,setAuthor,[...new Set(permitted.flatMap(v=>v.authors))].map(a=>[a,members[a]?.name||a]))}
      {select(tr('페이지'),page,setPage,visiblePages.map(p=>[p.id,p.name]))}{select(tr('할당'),assignment,setAssignment,assignments.map(([id])=>[id,id]))}
      {select(tr('종류'),kind,setKind,Object.entries(kindLabels()))}
      <DateField label={tr('시작일')} value={from} onChange={setFrom} max={to}/>
      <DateField label={tr('종료일')} value={to} onChange={setTo} min={from}/>
      <label className="vh-named"><input type="checkbox" checked={named} onChange={e=>setNamed(e.target.checked)}/>{tr('이름 지정 버전만')}</label></div></details>
    {error&&<p role="alert">{error}</p>}{notice&&<p role="status">{notice}</p>}
    {participant===undefined&&!error?<p>{tr('불러오는 중…')}</p>:!filtered.length&&<p>{tr('표시할 버전이 없습니다.')}</p>}
    {scope?.version&&participant!==undefined&&!v&&<p role="status">{tr('이 문서에서 버전을 찾을 수 없습니다.')}</p>}
    <Timeline grants={grants} times={new Map(permitted.map(v=>[v.id,v.utc_seconds]))} versions={filtered} pages={visiblePages} allowed={detailPages} object={scope?.object} open={open} colors={colors}/>
    {participant!==undefined&&<details open={journal} onToggle={e=>setJournal(e.currentTarget.open)}><summary>{tr('세부 변경 기록')}</summary>
      {journal&&<Journal key={revision} object={scope?.object} filters={between} pages={detailPages}
      restore={admin&&props.writable?d=>{setDetail(d);setSelected('');choice('restore');}:undefined}/>}</details>}
    {admin&&<div className="vh-bar">{(['cleanup','verify','activity'] as const).map(m=><button key={m} onClick={()=>{setSelected('');setMode(m);}}>{titles[m]}</button>)}</div>}
    {safeMode&&<Dialog title={titles[safeMode]} close={()=>{if(!busy)clear();}}>
      {safeMode==='preview'&&v?<Preview key={v.id+':'+(allowed||[]).join('/')} version={v} versions={permitted} pages={visiblePages} initialPage={page} writable={props.writable} participant={!!participant}
        document={props.document} archiveScope={archiveScope} allowed={allowed} grants={grants} request={v.host||head?.[1]===v.id?restoreRequest(v.id):undefined} act={choice} go={(...args)=>{clear();props.go(...args,allowed);}}/>:
      safeMode==='verify'||safeMode==='cleanup'?<Maintenance key={safeMode} mode={safeMode} versions={permitted} writable={props.writable} changed={reload} busy={setBusy}/>:
      safeMode==='activity'?<Activity writable={props.writable}/>:safeMode!=='preview'&&admin?<Actions key={safeMode} action={safeMode} version={v} detail={detail} pages={[...new Map([...historicalPages,...visiblePages].map(p=>[p.id,p])).values()]}
        selected={scope?.object?[scope.object]:props.selection} stories={props.stories} assignments={assignments.map(([id])=>id)} initialPage={page} applied={props.applied} busy={setBusy}
        done={message=>{clear();setNotice(message);reload();}}/>:null}</Dialog>}</div>;
}

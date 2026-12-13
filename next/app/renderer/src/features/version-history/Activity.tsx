import { DateField } from './DateField';
import { useEffect, useState } from 'react';
import { tr, useLanguage } from '../../i18n';
import { useCollaboration } from '../collab/session';
import { actionLabels, activityText } from './activityText';
import { history, dateLimit } from './model';

interface Row{id:string;event:{utc_seconds:number;author:string;payload:{Activity:{action:string;description:string}}}}
export function Activity({writable}:{writable:boolean}){
  const lang=useLanguage(),[rows,setRows]=useState<Row[]>([]),[missing,setMissing]=useState<string[]>([]);
  const [author,setAuthor]=useState(''),[action,setAction]=useState(''),[from,setFrom]=useState(''),[to,setTo]=useState('');
  const [format,setFormat]=useState('csv'),[path,setPath]=useState('activity'),[error,setError]=useState(''),[notice,setNotice]=useState(''),[busy,setBusy]=useState(false);
  const [authors,setAuthors]=useState<string[]>([]),[actions,setActions]=useState<string[]>([]);
  const status=useCollaboration().snapshot?.status;
  const person=(id:string)=>status?.members?.[id]?.name||status?.devices?.[id]?.name||id;
  const actionsById=actionLabels();
  const filters={author:author||undefined,action:action||undefined,from:dateLimit(from),to:dateLimit(to,true)};
  useEffect(()=>{let live=true;setError('');setNotice('');
    history<{records:Row[];missing:string[]}>('activity',filters).then(r=>{
      if(!live)return;setRows(r.records.slice().reverse());setMissing(r.missing);
      if(!author&&!action&&!from&&!to){setAuthors([...new Set(r.records.map(r=>r.event.author))]);setActions([...new Set(r.records.map(r=>r.event.payload.Activity.action))]);}
    }).catch(e=>{if(live){setRows([]);setError(e.message);}});return ()=>{live=false;};
  },[author,action,from,to]);
  async function save(){setBusy(true);setError('');try{
    const r=await history<{path:string;records:number}>('exportActivity',{...filters,path:path+'.'+format});setNotice(tr('{0}개 기록을 내보냈습니다. {1}',{0:r.records,1:r.path}));
  }catch(e){setError((e as Error).message);}finally{setBusy(false);}}
  return <><div className="vh-filters">{([[tr('작성자'),author,setAuthor,authors],[tr('종류'),action,setAction,actions]] as const).map(([label,value,set,options])=><label key={label}>{label}<select value={value} onChange={e=>set(e.target.value)}><option value="">{tr('전체')}</option>{options.map(s=><option key={s} value={s}>{set===setAuthor?person(s):actionsById[s]||s}</option>)}</select></label>)}
    <DateField label={tr('시작일')} value={from} onChange={setFrom} max={to}/>
    <DateField label={tr('종료일')} value={to} onChange={setTo} min={from}/></div>
    <ol>{rows.map(({id,event:e})=><li key={id}><time>{new Date(e.utc_seconds*1000).toLocaleString(lang)}</time> · {person(e.author)} · {activityText(e.payload.Activity.action,e.payload.Activity.description,person)}</li>)}</ol>
    {!rows.length&&<p>{tr('표시할 활동이 없습니다.')}</p>}{!!missing.length&&<p>{tr('누락된 기록 {0}개',{0:missing.length})}</p>}
    <div className="vh-bar"><label>{tr('프로젝트 내 파일 이름')} <input value={path} onChange={e=>setPath(e.target.value)}/></label>
    <select aria-label={tr('출력 형식')} value={format} onChange={e=>setFormat(e.target.value)}><option value="csv">CSV</option><option value="pdf">PDF</option></select>
    <button disabled={!path.trim()||busy||!writable} onClick={()=>void save()}>{tr('내보내기')}</button></div><p role="status">{error||notice}</p></>;
}

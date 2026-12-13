import { sharedVersionName } from './model';
import { useEffect, useState } from 'react';
import { tr, useLanguage } from '../../i18n';
import { autoRuns, placed, changeName, category, grouped, history, kindLabels, pageName, type Change, type Page, type Version } from './model';

import { useObjectLabels } from '../../ui/objectLabels';
import { Journal } from './Journal';

function Details({version,allowed,object,grants}:{grants?:Record<string,string[]>;version:Version;allowed?:string[];object?:string}){
  const [changes,setChanges]=useState<Change[]>(),[error,setError]=useState('');
  useEffect(()=>{let live=true;history<{info:{revision:{meta:{changes:Change[]}}}}>('get',{version:version.id}).then(r=>{
    if(live)setChanges(r.info.revision.meta.changes.map(c=>placed(c,grants)).filter(c=>(!object||c.id===object)&&(!allowed||c.pages.length>0&&c.pages.every(p=>allowed.includes(p)))));
  }).catch(e=>{if(live)setError(e.message);});return ()=>{live=false;};},[version.id,object,allowed?.join('/'),grants]);
  const labels=useObjectLabels((changes||[]).map(c=>c.id),version.id);
  if(!changes?.length)return <p>{error||(changes?tr('변경 사항이 없습니다.'):tr('불러오는 중…'))}</p>;
  return <ul>{changes.map((c,i)=><li key={i}>{category(c.category)} · {changeName(c,labels[c.id])} · {c.authors.join(', ')}</li>)}</ul>;
}
function Row({v,pages,open,colors,allowed,object,times,grants}:{grants?:Record<string,string[]>;v:Version;times:Map<string,number>;pages:Page[];open:(v:Version)=>void;colors:Record<string,string>;allowed?:string[];object?:string}){
  const [details,setDetails]=useState(false),lang=useLanguage(),date=new Date(v.utc_seconds*1000);
  const parentTimes=v.parents.map(id=>times.get(id));
  const since=parentTimes.length&&parentTimes.every(t=>t!==undefined)?Math.max(...parentTimes as number[]):undefined;
  return <article className="vh-version"><button className="vh-entry" onClick={()=>open(v)}>
    <span><time>{date.toLocaleTimeString(lang,{hour:'2-digit',minute:'2-digit'})}</time> <small>{kindLabels()[v.kind]||v.kind}</small></span>
    {v.host&&<strong>{sharedVersionName(v.sequence)}</strong>}{v.name&&<strong>{v.name}</strong>}{v.externalArchive&&<strong>{tr('외부에서 변경된 버전')}</strong>}{v.note&&<span>{v.note}</span>}
    <span>{v.authors.map(a=><span key={a}><i style={{background:colors[a]||'var(--accent, #5989ad)'}}/>{a} </span>)}</span>
    {!!v.pages.length&&<span>{tr('페이지')} {v.pages.map(p=>pageName(p,pages)).join(', ')}</span>}
  </button>{!v.host&&<details onToggle={e=>setDetails(e.currentTarget.open)}><summary>{tr('세부 변경')}</summary>
    {details&&<><Details grants={grants} version={v} allowed={allowed} object={object}/>
      {v.kind==='Auto'&&since!==undefined&&<Journal filters={{from:since+1,to:v.utc_seconds}} pages={allowed} object={object}/>}</>}</details>}</article>;
}
type Props=Omit<Parameters<typeof Row>[0],'v'>&{versions:Version[]};
export function Timeline({versions,...props}:Props){
  const lang=useLanguage(),days=grouped(versions,v=>new Date(v.utc_seconds*1000).toLocaleDateString(lang,{dateStyle:'long'}));
  return <div className="vh-timeline">{days.map(([day,rows])=><section key={day}><h3>{day}</h3>{autoRuns(rows).map(run=>
    run.length===1?<Row key={run[0].id} v={run[0]} {...props}/>:<details key={run[0].id}><summary>{tr('자동 저장 버전 {0}개',{0:run.length})}</summary>
      {run.map(v=><Row key={v.id} v={v} {...props}/>)}</details>)}</section>)}</div>;
}

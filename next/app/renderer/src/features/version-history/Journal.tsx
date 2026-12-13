import { useEffect, useState } from 'react';
import { useObjectLabels } from '../../ui/objectLabels';
import { tr, useLanguage } from '../../i18n';
import { history, changeName, category, type Change, type Fields } from './model';
import type { DetailTarget } from './Actions';

interface Entry{id:string;event:{utc_seconds:number;author:string;payload:{Journal:{command:string;changes:{change:Change}[]}}}}
export function Journal({filters,object,pages,restore}:{filters:Fields;object?:string;pages?:string[];restore?:(d:DetailTarget)=>void}){
  const [rows,setRows]=useState<Entry[]>([]),[error,setError]=useState(''),lang=useLanguage();
  useEffect(()=>{let live=true;history<{details:Entry[]}>('list',{details:true}).then(r=>{if(live)setRows(r.details);})
    .catch(e=>{if(live)setError(e.message);});return ()=>{live=false;};},[]);
  const labels=useObjectLabels(rows.flatMap(r=>r.event.payload.Journal.changes.map(c=>c.change.id)),'');
  const entries=rows.flatMap(({id,event:e})=>{
    if((filters.author&&filters.author!==e.author)||(typeof filters.from==='number'&&filters.from>e.utc_seconds)||(typeof filters.to==='number'&&filters.to<e.utc_seconds))return [];
    return e.payload.Journal.changes.filter(({change:c})=>(!object||c.id===object)&&(!pages||c.pages.length>0&&c.pages.every(p=>pages.includes(p)))).map(({change:c})=><li key={id+c.id}>
      <time>{new Date(e.utc_seconds*1000).toLocaleString(lang)}</time> · {e.author}<br/>{category(c.category)} · {changeName(c,labels[c.id])}
      {restore&&<button onClick={()=>restore({change:id,id:c.id,story:c.kind.toLowerCase()==='story'})}>{tr('선택 항목 복원')}</button>}</li>);
  });
  return entries.length?<ul>{entries}</ul>:<p>{error||tr('변경 사항이 없습니다.')}</p>;
}

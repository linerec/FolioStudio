import { useState } from 'react';
import { tr } from '../../i18n';
import type { ComparisonChange } from './CompareView';

export function ChangeList({changes}:{changes:ComparisonChange[]}){
  const [by,setBy]=useState<'pages'|'authors'>('pages');
  if(!changes.length)return <p>{tr('변경 사항이 없습니다.')}</p>;
  const grouped=changes.some(c=>c.pages||c.authors);
  const groups=new Map<string,ComparisonChange[]>();
  for(const c of changes){
    const labels=c[by]?.length?c[by]!:[by==='pages'?tr('문서 전체'):tr('작성자 미상')];
    for(const key of new Set(labels)){
      const rows=groups.get(key);
      if(rows)rows.push(c);else groups.set(key,[c]);
    }
  }
  return <>{grouped&&<label>{tr('묶기')} <select value={by} onChange={e=>setBy(e.target.value as typeof by)}>
    <option value="pages">{tr('페이지별')}</option><option value="authors">{tr('작성자별')}</option></select></label>}
    {[...groups].map(([label,rows])=><section key={label}>{grouped&&<h3>{label}</h3>}<ul>{rows.map((c,i)=><li key={i}>
      {c.go?<button onClick={c.go}>{c.name}</button>:<b>{c.name}</b>} {c.before&&<del>{c.before}</del>} {c.after&&<ins>{c.after}</ins>}
      {c.words?.map((w,i)=><div key={i} className="collab-words"><del>{w.removed.join(' ')}</del> <ins>{w.inserted.join(' ')}</ins></div>)}</li>)}</ul></section>)}</>;
}

import { useEffect, useState } from 'react';
import { currentLanguage, tr } from '../../i18n';
import { formatObject, useObjectLabels } from '../../ui/objectLabels';
import { query } from './api';

type Change = {id:string; object:string; time:number};
type List = {detected:boolean; changes:Change[]};

export function ReceivedAgain({document,revision}:{document:string; revision?:number}) {
  const [list,setList]=useState<List>(), [error,setError]=useState('');
  useEffect(()=>{
    let live=true;
    setList(undefined);
    setError('');
    void query<List>('files.receivedAgain',{document}).then(result=>{if(live)setList(result);})
      .catch(e=>{if(live)setError(String(e));});
    return ()=>{live=false;};
  },[document,revision]);
  const labels=useObjectLabels(list?.changes.map(c=>c.object)||[],document,revision);
  if(error)return <p role="alert">{error}</p>;
  if(!list?.detected)return null;
  return <section className="collab-received-again">
    <h3>{tr('복원 후 다시 받은 변경')}</h3>
    {list.changes.length?<ul>{list.changes.map(c=><li key={c.id}>
      {formatObject(labels[c.object])} · {new Date(c.time*1000).toLocaleString(currentLanguage())}
    </li>)}</ul>:<p>{tr('이 문서에서 다시 받은 변경이 없습니다.')}</p>}
  </section>;
}

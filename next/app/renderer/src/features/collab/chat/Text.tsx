import { VersionLinks } from './versionLinks';
import { sharedVersionName } from '../../version-history/model';
import { useContext, useState } from 'react';
import { tr, useLanguage } from '../../../i18n';
export function Text({value}:{value:string}){
  const versions=useContext(VersionLinks),lang=useLanguage();
  function label(ref:string){
    const v=versions.get(ref);
    return v?sharedVersionName(v.sequence)+' · '+new Date(v.utc_seconds*1000).toLocaleTimeString(lang,{hour:'numeric',minute:'2-digit'}):tr('버전 기록 보기');
  }
  const [address,setAddress]=useState('');
  return <><span>{value.split(/(https?:\/\/[^\s<>]+|folio-version:[\w-]+:[a-f0-9]{64})/gi).map((part,i)=>
    part.startsWith('folio-version:')?<button className="team-link" key={i} onClick={()=>{
      const [,document,version]=part.split(':');window.dispatchEvent(new CustomEvent('folio-history-reference',{detail:{document,version}}));
    }}>{label(part)}</button>:/^https?:\/\//i.test(part)?<button className="team-link" key={i} onClick={()=>setAddress(part)}>{part}</button>:part)}</span>
    {address && <span className="team-confirm"><code>{address}</code>
      <button onClick={()=>{void window.folio.openExternal(address);setAddress('');}}>{tr('브라우저에서 열기')}</button>
      <button onClick={()=>setAddress('')}>{tr('취소')}</button></span>}</>;
}

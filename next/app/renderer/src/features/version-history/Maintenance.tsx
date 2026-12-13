import { useEffect, useState } from 'react';
import { tr, useLanguage } from '../../i18n';
import { history, type Version } from './model';

type Plan={retired:string[];removed:number;bytes:number;objectBytes:number};
type Report={damaged:string[];incomplete:string[];issues:string[];objects:number;versions:number;diverged:Record<string,string[]>};
export function Maintenance({mode,versions,writable,changed,busy}:{mode:'cleanup'|'verify';versions:Version[];writable:boolean;changed:()=>void;busy:(b:boolean)=>void}){
  const [plan,setPlan]=useState<Plan>(),[report,setReport]=useState<Report>(),[repaired,setRepaired]=useState<string[]>([]);
  const [working,setWorking]=useState(false),[error,setError]=useState(''),[confirm,setConfirm]=useState(false),[notice,setNotice]=useState('');
  const lang=useLanguage(),bytes=(n:number)=>new Intl.NumberFormat(lang,{style:'unit',unit:'byte'}).format(n);
  const title=(id:string)=>versions.find(v=>v.id===id)?.name||id;
  useEffect(()=>{let live=true;
    (mode==='cleanup'?history<Plan>('cleanup').then(p=>{if(live)setPlan(p);}):history<Report>('verify').then(r=>{if(live)setReport(r);}))
      .catch(e=>{if(live)setError(e.message);});return ()=>{live=false;};
  },[mode]);
  async function run(){
    setError('');setWorking(true);busy(true);
    try{if(mode==='cleanup'){
      const r=await history<Plan>('cleanup',{execute:true});setNotice(tr('버전 {0}개를 정리했습니다.',{0:r.retired.length}));
      setConfirm(false);setPlan(await history<Plan>('cleanup'));changed();
    }else{
      const r=await history<Report>('verify',{repair:true}),bad=new Set([...r.damaged,...r.incomplete]);
      setRepaired([...new Set([...(report?.damaged||[]),...(report?.incomplete||[])])].filter(id=>!bad.has(id)));setReport(r);changed();
    }}catch(e){setError((e as Error).message);}finally{setWorking(false);busy(false);}
  }
  return <>{plan&&<><dl><dt>{tr('저장된 기록 개체 용량')}</dt><dd>{bytes(plan.objectBytes)}</dd><dt>{tr('정리 후 줄어드는 용량')}</dt><dd>{bytes(plan.bytes)}</dd>
    <dt>{tr('삭제 예정 개체')}</dt><dd>{plan.removed}</dd></dl><h3>{tr('삭제 예정 버전')} · {plan.retired.length}</h3><ul>{plan.retired.map(id=><li key={id}>{title(id)}</li>)}</ul>
    {confirm&&<p role="alert">{tr('정리한 기록은 되돌릴 수 없습니다. 계속하시겠습니까?')}</p>}
    <button disabled={!writable||working||!(plan.removed||plan.retired.length||plan.bytes>0)} onClick={()=>confirm?void run():setConfirm(true)}>{confirm?tr('삭제 확인'):tr('버전 기록 정리')}</button></>}
    {report&&<><p>{tr('버전 {0}개 · 개체 {1}개 검사',{0:report.versions,1:report.objects})}</p>
    {([[tr('손상된 버전'),report.damaged],[tr('불완전한 버전'),report.incomplete],[tr('복구된 버전'),repaired],[tr('분기된 기록'),Object.entries(report.diverged).map(([doc,heads])=>doc+' · '+heads.map(title).join(', '))],[tr('검사 결과'),report.issues]] as [string,string[]][]).map(([label,items])=><section key={label}><h3>{label} · {items.length}</h3>{!!items.length&&<ul>{items.map((s,i)=><li key={i}>{title(s)}</li>)}</ul>}</section>)}
    <button disabled={!writable||working||!report.issues.length} onClick={()=>void run()}>{tr('백업에서 복구')}</button></>}
    {!plan&&!report&&!error&&<p>{tr('불러오는 중…')}</p>}<p role="status">{error||notice}</p></>;
}

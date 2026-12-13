import { useState } from 'react';
import { tr } from '../../i18n';
import { query } from './api';
import { useCollaboration } from './session';
import { DiagnosticSteps, type DiagnosticResult as Result } from './DiagnosticSteps';
type Finding=Result['findings'][number];
function remedy(f:Finding) {
  switch(f.remedy.action) {
    case 'choosePort':return tr('사용 중인 포트입니다. 다른 포트를 선택하십시오.');
    case 'checkInterface':return tr('네트워크 어댑터와 연결 상태를 확인하십시오.');
    case 'allowFirewall':return tr('방화벽에서 수신 연결을 허용하십시오.');
    case 'reviewBlockingRule':return tr('방화벽의 차단 규칙을 확인하십시오.');
    case 'useOfficialServer':return tr('공식 서버를 통해 연결하십시오.');
    case 'checkIpv6':return tr('IPv6 수신 연결 설정을 확인하십시오.');
    case 'forwardTcp':return tr('공유기에서 외부 TCP 포트 {0}을 {1}의 포트 {2}로 전달하도록 설정하십시오.',{0:f.remedy.external_port,1:f.remedy.internal,2:f.remedy.internal_port});
    default:return tr('다른 네트워크에서 수신 연결을 확인하십시오.');
  }
}
export function Diagnostics() {
  const r=useCollaboration(),[port,setPort]=useState(47100),[result,setResult]=useState<Result|null>(null),[confirm,setConfirm]=useState(false);
  const [stage,setStage]=useState('');
  const test=async()=>{
    setResult(null);setConfirm(false);
    const id=crypto.randomUUID();
    const off=window.folio.onEvent(event=>{
      const update=event as unknown as {event:string;test?:string;stage:string};
      if(update.event==='collab.net.progress'&&update.test===id)setStage(update.stage);
    });
    try {setResult(await query<Result>('net.test',{test:id,options:{port}}));}
    finally {off();setStage('');}
  };
  return <><DiagnosticSteps result={result} stage={stage}/>
    <form onSubmit={e=>{e.preventDefault();void r.run(test);}}><label>{tr('수신 포트')}<input type="number" min="1" max="65535" required value={port} onChange={e=>{setPort(+e.target.value);setResult(null);}}/></label><button>{tr('연결 검사 시작')}</button></form>
    {r.busy&&<progress aria-label={tr('연결 검사 중…')}/>}
    {result&&<><h3>{result.level==='internet'?tr('인터넷 연결 가능'):result.level==='office'?tr('로컬 네트워크 연결 가능'):tr('연결할 수 없음')}</h3>
    {result.paths.map(p=><p key={p.local}>{p.local} · {p.listening?tr('수신 대기 중'):tr('수신 실패')} · {p.observed||tr('외부 주소 미확인')} · {p.inbound===true?tr('외부 수신 확인'):tr('외부 수신 미확인')}</p>)}
    <ul>{result.findings.map((f,i)=><li key={i}>{remedy(f)}</li>)}</ul>
    {result.findings.some(f=>f.remedy.action==='allowFirewall')&&<><p>{tr('방화벽 규칙을 변경하려면 관리자 권한이 필요합니다.')}</p><div className="collab-actions"><button onClick={()=>setConfirm(true)}>{tr('방화벽 허용…')}</button>
    {confirm&&<button className="primary" onClick={()=>void r.run(async()=>{await query('net.firewallAllow',{port,consent:'userConfirmed'});await test();})}>{tr('수신 연결 허용 확인')}</button>}</div></>}</>}</>;
}

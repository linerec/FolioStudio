import { tr } from '../../i18n';

export type DiagnosticResult = {
  level: string; port: number; firewall: { state: 'disabled'|'allowRule'|'blockRule'|'enabled'|'unknown' };
  gateway?: string; routerExternal?: string; protocols: string[];
  paths: { local:string; listening:boolean; observed?:string; inbound?:boolean }[];
  findings: { reason:string; remedy:{ action:string; gateway?:string; internal?:string; internal_port?:number; external_port?:number } }[];
};

export function DiagnosticSteps({result:r,stage}:{result:DiagnosticResult|null;stage:string}) {
  const unknown=tr('확인되지 않음');
  const paths=r?.paths||[];
  const firewall={disabled:tr('방화벽 꺼짐'),allowRule:tr('수신 허용 규칙 있음'),blockRule:tr('수신 차단 규칙 있음'),enabled:tr('방화벽 켜짐'),unknown};
  const incoming=paths.some(p=>p.inbound===true);
  const rows=[
    [tr('수신 포트'),paths.some(p=>p.listening)?tr('수신 대기 중'):tr('수신 실패')],
    [tr('운영체제 방화벽'),r&&firewall[r.firewall.state]],
    [tr('이 컴퓨터의 주소'),paths.map(p=>p.local).join(', ')],
    [tr('공유기 정보'),[r?.gateway,r?.routerExternal,...(r?.protocols||[])].filter(Boolean).join(' · ')],
    [tr('외부에서 확인한 주소'),paths.flatMap(p=>p.observed?[p.observed]:[]).join(', ')],
    [tr('외부 수신 검사'),incoming?tr('외부 수신 확인'):paths.some(p=>p.inbound===false)?tr('수신 실패'):unknown],
    [tr('다른 네트워크에서 확인'),incoming?tr('외부 수신 확인'):tr('다른 네트워크에서 수신 연결을 확인하십시오.')]
  ];
  const stages=['port','firewall','addresses','router','observed','inbound','manual'];
  return <ol className="collab-steps">{rows.map(([label,value],i)=><li key={label} aria-current={stage===stages[i]?'step':undefined}><strong>{label}</strong>{stage===stages[i]&&<span>{tr('연결 검사 중…')}</span>}{r&&<span>{value||unknown}</span>}</li>)}</ol>;
}

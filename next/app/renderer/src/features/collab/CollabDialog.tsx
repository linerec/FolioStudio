import { useEffect, useRef } from 'react';
import { tr } from '../../i18n';
import { useCollaboration } from './session';
import { ClosedArchive } from './ClosedArchive';
import { Members } from './Members';
import { Assign, Submit } from './Assignments';
import { Review } from './Review';
import { Conflicts } from './Conflicts';
import { Servers } from './Servers';
import { Diagnostics } from './Diagnostics';
import { Files } from './Files';
import { HostTransfer } from './HostTransfer';
import { Join } from './Join';
import { JoinButton, Overview } from './Overview';
import './collab.css';

export function CollabDialog() {
  const r=useCollaboration(), d=r.dialog, ref=useRef<HTMLDialogElement>(null);
  useEffect(()=>{if(d && !ref.current?.open)ref.current?.showModal();},[d]);
  if(!d)return null;
  const title={space:tr('협업 공간'),join:tr('협업 공간에 들어가기'),members:tr('참여자 관리'),assign:tr('할당하기'),review:tr('제출 검토'),conflicts:tr('충돌 해결'),servers:tr('공식 서버'),diagnostics:tr('연결 진단'),submit:tr('검토를 위해 제출'),files:tr('프로젝트 파일'),hostTransfer:tr('호스트 기기 이전')}[d.screen];
  const body={space:r.snapshot?<><Overview/>{r.snapshot.status.members && <ClosedArchive key={r.view.document}/>}</>:<><Servers opening/><div className="collab-row"><JoinButton/></div><ClosedArchive key={r.view.document}/></>,join:<Join/>,members:<Members/>,assign:<Assign/>,review:<Review/>,conflicts:<Conflicts/>,servers:<Servers/>,diagnostics:<Diagnostics/>,submit:<Submit/>,files:<Files/>,hostTransfer:<HostTransfer/>}[d.screen];
  return <dialog className="collab-dialog" ref={ref} aria-labelledby="collab-title" onCancel={e=>{e.preventDefault();if(!r.busy)r.setDialog(null);}}>
    <header><h2 id="collab-title">{title}</h2><button disabled={r.busy} onClick={()=>r.setDialog(null)}>{tr('닫기')}</button></header>
    {r.notice&&<p role="alert">{r.notice}</p>}
    <fieldset key={d.screen+'-'+(d.id||'')} disabled={r.busy}>{body}</fieldset>
  </dialog>;
}

import { WithdrawnCopy } from './WithdrawnCopy';
import { OpenAssignment } from './OpenAssignment';
import { LeaveSpace } from './LeaveSpace';
import { RemoveCopy } from './RemoveCopy';
import { CloseSpace } from './CloseSpace';
import { AssetCleanup } from './AssetCleanup';
import { tr, useLanguage } from '../../i18n';
import { keptLabel, phaseLabel, permissionLabel, query, type Presence } from './api';
import { showCollab, useCollaboration } from './session';

function participantNotice(status:import('./api').Status, assignments:Record<string,import('./api').Assignment>, lang:string, document?:string) {
  if(status.closed||status.members)return;
  if(document&&status.withdrawn?.[document]?.pages.length)return status.accessRemoved
    ? tr('참여 권한이 해제되었습니다. 이 작업 사본은 읽기 전용입니다.')
    : tr('할당이 변경되었습니다. 할당이 종료된 페이지는 읽기 전용입니다.');
  if(!status.connected && (status.outgoing?.deposited??0)>0){
    const expiry=status.outgoing?.expiresAt;
    if(expiry){
      const date=new Date(expiry*1000);
      if(Number.isFinite(date.getTime())){
        const day=date.toLocaleDateString(lang,{year:'numeric',month:'long',day:'numeric'});
        return date.getTime()<=Date.now()
          ? tr('서버 보관 기간이 {0}에 끝난 변경이 있습니다. 이 컴퓨터에 보관한 변경은 호스트에 다시 연결하면 전송됩니다.',{0:day})
          : tr('전송 대기 변경 중 서버에서 확인한 가장 이른 보관 만료일은 {0}입니다. 만료 전에 호스트에 다시 연결하십시오. 변경은 이 컴퓨터에도 보관됩니다.',{0:day});
      }
    }
    return tr('서버는 전송 대기 변경을 최초 접수일부터 30일간 보관합니다. 만료 전에 호스트에 다시 연결하십시오. 변경은 이 컴퓨터에도 보관됩니다.');
  }
  if(document&&status.connected&&Array.isArray(status.openDocuments)&&!status.openDocuments.includes(document)&&Object.values(assignments).some(a=>a.document===document&&a.phase!=='Revoked'))return tr('호스트가 이 문서를 닫았습니다. 호스트가 문서를 다시 열면 대기 중인 변경을 전송합니다.');
}

export function Overview() {
  const r=useCollaboration(), snap=r?.snapshot, lang=useLanguage();
  if (!snap) return <div className="collab-panel"><button onClick={()=>showCollab('space')}>{tr('협업 공간…')}</button> <JoinButton/></div>;
  const {status,assignments,positions}=snap, host=!!status.members;
  const notice=participantNotice(status,assignments,lang,r.view.document);
  return <section className="collab-panel"><h3>{tr('협업 현황')}</h3>
    <div className="collab-row">{host&&<><button onClick={()=>showCollab('members')}>{tr('참여자 관리')}</button><AssignButton/><button onClick={()=>showCollab('review')}>{tr('제출 검토')}</button>
      <button onClick={()=>{r.setDialog(null);r.view.conflicts();}}>{tr('충돌 {0}건',{0:Object.values(snap.conflicts).filter(c=>c.document===r.view.document).length})}</button></>}
    <button onClick={()=>showCollab('diagnostics')}>{tr('연결 진단')}</button><button onClick={()=>showCollab('files')}>{tr('프로젝트 파일')}</button>
    {host&&<button onClick={()=>showCollab('hostTransfer')}>{tr('호스트 기기 이전…')}</button>}</div>
    {notice&&<p role="status">{notice}</p>}
    {!host&&r.view.document&&status.withdrawn?.[r.view.document]&&<WithdrawnCopy document={r.view.document}/>}
    {host ? <><CloseSpace status={status}/><AssetCleanup/></> : <LeaveSpace/>}
    {!Object.keys(assignments).length&&<p>{tr('할당된 페이지가 없습니다.')}</p>}
    {!host&&Object.keys(assignments).length>0&&<h4>{tr('내 할당')}</h4>}
    {Object.entries(assignments).map(([id,a])=><article key={id}>{host&&<strong>{status.members?.[a.person]?.name || tr('참여자')}</strong>}
      <p>{a.pages.map(page=>r.view.pages.find(p=>p.id===page)?.name || page).join(', ')} · {phaseLabel(a)} · {permissionLabel(a.permission)}{(a.keptThreads || snap.status.keptThreads?.[id] || []).map(k=><span key={k.story}> · {keptLabel(k)}</span>)}</p>
      {!host&&a.phase!=='Revoked'&&<div className="collab-row"><OpenAssignment id={id} assignment={a}/><button onClick={()=>void r.run(async()=>{
        const previousCopy=await window.folio.chooseFolder(tr('이전 작업 사본 폴더'));
        if(!previousCopy)return;
        const {reconnected:c}=await query<{reconnected:{applied:number,conflicts:number,queued:number,held:number}}>('workingCopy.get',{document:a.document,previousCopy});
        r.setNotice(tr('반영 {0}건 · 충돌 {1}건 · 전송 대기 {2}건 · 이전 사본에 보관 {3}건',{0:c.applied,1:c.conflicts,2:c.queued,3:c.held}));
      })}>{tr('이전 작업 사본 연결…')}</button><button disabled={!['Editing','Submitted'].includes(a.phase)} onClick={()=>showCollab('submit',id)}>{tr('검토를 위해 제출')}</button></div>}
      {!host&&<RemoveCopy document={a.document}/>}</article>)}
    {!!positions.length&&<h4>{tr('실시간 표시')}</h4>}{positions.map(p=><div className="collab-row" key={p.device}><span>{p.name||(p.host?tr('호스트'):tr('참여자'))}</span>
      <FollowButton peer={p}/></div>)}
  </section>;
}
export function FollowButton({peer}:{peer:Presence}) {
  const r=useCollaboration();
  return <button onClick={()=>void r.run(async()=>{
    await query(peer.following?'presence.unfollow':'presence.follow',{device:peer.device});
    await r.refresh();
  })}>{peer.following?tr('따라가기 중지'):tr('따라가기')}</button>;
}
export function JoinButton() {return <button onClick={()=>showCollab('join')}>{tr('협업 공간에 들어가기')}</button>;}
export function AssignButton({page}:{page?:string}) {
  return useCollaboration()?.snapshot?.status.members?<button onClick={()=>showCollab('assign',page)}>{tr('할당하기…')}</button>:null;
}
export function PageBadge({page}:{page?:string}) {
  const r=useCollaboration(), snap=r?.snapshot;
  if (!snap||!page)return null;
  const a=Object.values(snap.assignments).find(a=>a.document===r.view.document&&a.pages.includes(page)&&a.phase!=='Revoked');
  const member=a&&snap.status.members?.[a.person];
  return <>{a&&<i className="collab-stripe" style={{backgroundColor:member?.color||snap.status.color}} title={member?.name||tr('내 할당')}/>}
    <span className="collab-dots">{snap.positions.filter(p=>p.position.document===r.view.document&&p.position.page===page).map(p=><i key={p.device} style={{backgroundColor:p.color||undefined}} title={p.name||tr('호스트')}/>)}</span></>;
}
export function CollabStatus() {
  const r=useCollaboration(), s=r.snapshot?.status, lang=useLanguage();
  if (r.download) {
    const {received,total}=r.download;
    return <label className="collab-status" role="status">{tr('작업 사본 다운로드')}
      <progress max={total||1} value={total?received:undefined}/>
      {total>0 && Math.floor(received/total*100)+'%'}</label>;
  }
  if (!s) return r.notice&&!r.dialog?<output className="collab-status" role="status">{r.notice}<button onClick={()=>r.setNotice('')}>{tr('닫기')}</button></output>:null;
  const attention=s.outgoing?.needsAttention||0;
  const pending=Math.max(0,(s.outgoing?.pending||0)-attention);
  const selected=!s.members && Object.values(s.keptThreads||{}).flat().find(k=>
    k.sections && k.sections.length>1 && (r.view.text?.story===k.story || k.frames.some(id=>r.view.selection.includes(id))));
  const region=r.regions.find(a=>a.id===s.region), ms=region?.servers.find(a=>a.status?.measurement)?.status?.measurement?.medianMs;
  return <div className="collab-status" role="status"><button onClick={r.view.overview}>{tr('협업 현황')}</button>
    {!!s.members&&!!s.loginLocks?.length&&<button onClick={()=>showCollab('members')}>{tr('반복된 인증 실패 · 참여자 {0}명',{0:s.loginLocks.length})}</button>}
    {!!s.members&&!!s.blockedDevices?.length&&<button onClick={()=>showCollab('members')}>{tr('변경 거절로 연결 해제된 기기 {0}대',{0:s.blockedDevices.length})}</button>}
    {s.hostChanged&&<span>{tr('호스트 기기가 변경되었습니다.')} <button onClick={()=>void r.run(async()=>{
      await query('host.confirm',{generation:s.hostChanged});await r.refresh();
    })}>{tr('새 호스트 기기 확인')}</button></span>}
    <span>{s.closed?tr('협업 공간 종료됨'):s.members||s.connected?tr('협업 공간에 연결됨'):tr('오프라인')}</span>
    {!s.members&&<>{(pending>0||!attention)&&<span>{pending?tr('전송 대기 중인 변경 {0}건',{0:pending}):tr('동기화됨')}</span>}
    {attention>0&&<span>{tr('확인 필요 {0}건',{0:attention})}</span>}
    {selected&&<span>{keptLabel(selected)}</span>}<span>{tr('충돌 {0}건',{0:s.conflictCount||0})}</span>
    {s.connected&&s.route&&<span>{s.route==='direct'?tr('직접 연결'):tr('중계 연결')}</span>}</>}
    <button onClick={()=>showCollab('servers')}>{region?(lang==='ko'?region.nameKo:region.nameEn):s.region}{ms!==undefined?' · '+tr('{0}ms',{0:ms}):''}</button>
    {participantNotice(s,r.snapshot?.assignments||{},lang,r.view.document)&&<button onClick={r.view.overview}>{tr('협업 안내 확인')}</button>}
    {!s.members&&!!r.view.missingFonts?.length&&<button onClick={()=>showCollab('files')}>{tr('없는 글꼴 {0}',{0:r.view.missingFonts.length})}</button>}
    {r.snapshot?.positions.some(p=>p.host&&p.position.document===r.view.document&&p.position.page===r.view.pages[r.view.current]?.id)&&<span>{tr('호스트가 이 페이지를 보고 있음')}</span>}
    {(r.fileNotice||s.projectRestored)&&<button onClick={()=>showCollab('files')}>{s.projectRestored?tr('호스트 프로젝트가 이전 상태로 복원되었습니다.'):r.fileNotice}</button>}
    {r.notice&&!r.dialog&&<span>{r.notice} <button onClick={()=>r.setNotice('')}>{tr('닫기')}</button></span>}</div>;
}

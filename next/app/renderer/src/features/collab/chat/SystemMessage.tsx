import { tr } from '../../../i18n';
import { useCollaboration } from '../session';

function eventLabel(event:string){
  switch(event){
    case 'assigned':return tr('페이지가 할당되었습니다.');
    case 'collab.withdraw':return tr('할당이 회수되었습니다.');
    case 'collab.review.finish':return tr('할당이 완료되었습니다.');
    case 'collab.review.requestChanges':return tr('호스트가 수정을 요청했습니다.');
    case 'approved':return tr('제출 버전을 승인하고 잠갔습니다.');
    case 'locked':return tr('호스트가 잠금을 설정했습니다.');
    case 'unlocked':return tr('호스트가 잠금을 해제했습니다.');
    case 'submitted':return tr('참여자가 작업을 제출했습니다.');
    case 'conflictResolved':return tr('호스트가 충돌을 해결했습니다.');
    default:return tr('시스템 메시지');
  }
}
export function useSystemMessage(text:string){
  const {view,snapshot}=useCollaboration();
  let event='',note='',pageId='',assignment='';
  try{
    const value=JSON.parse(text);
    if(typeof value.event==='string'){
      event=value.event;note=typeof value.note==='string'?value.note:'';
      pageId=value.page;assignment=value.assignment;
    }
  }catch{/* Older records contain plain text. */}
  const a=snapshot?.assignments[assignment],host=!!snapshot?.status.members;
  const visible=a && a.document===view.document && a.pages.includes(pageId) && (host || (a.phase!=='Complete' && a.phase!=='Revoked'));
  return {label:event?eventLabel(event):text,note,page:visible?view.pages.find(p=>p.id===pageId):undefined,view};
}
export function SystemMessage({text}:{text:string}){
  const {label,note,page,view}=useSystemMessage(text);
  return <div className="team-system">{label} {page && <button onClick={()=>view.go(page.index)}>{page.name||tr('페이지 {0}',{0:page.index+1})}</button>}{note && <p>{note}</p>}</div>;
}

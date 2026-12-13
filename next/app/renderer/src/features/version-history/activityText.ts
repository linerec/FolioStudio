import { tr } from '../../i18n';
import { kindLabels } from './model';

export function actionLabels():Record<string,string>{
  return {...kindLabels(),Permission:tr('권한'),Member:tr('참여자'),Device:tr('기기'),Connect:tr('연결'),
    Conflict:tr('충돌'),RequestChanges:tr('수정 요청됨'),Open:tr('협업 시작'),Close:tr('협업 종료')};
}
export function activityText(action:string,description:string,label:(s:string)=>string){
  const actions=actionLabels();
  try{
    const record:unknown=JSON.parse(description);
    if(Array.isArray(record)&&typeof record[0]==='string'){
      const names:Record<string,string>={memberAdded:tr('참여자 추가'),memberRemoved:tr('참여자 제거'),memberUpdated:tr('참여자 정보 변경'),
        passwordReset:tr('비밀번호 재설정'),deviceRemoved:tr('기기 제거'),unsafeChangesDisconnected:tr('반복된 변경 거절로 기기 연결 해제'),regionChanged:tr('지역 변경'),reassigned:tr('재할당'),
        assignmentOverdue:tr('할당 기한 초과'),'collab.withdraw':tr('제출 철회'),'collab.review.finish':tr('검토 완료'),conflictResolved:tr('충돌 해결 기록'),deletedPageRestored:tr('지워진 페이지 복원')};
      return [names[record[0]]||actions[action]||action,typeof record[1]==='string'?label(record[1]):''].filter(Boolean).join(' · ');
    }
  }catch{/* Older records can contain a plain description. */}
  return description||actions[action]||action;
}

import { formatObject, type ObjectLabel } from '../../ui/objectLabels';
import { tr } from '../../i18n';

export interface Version {
  host?:boolean; externalArchive?:boolean;
  id:string; sequence:number; utc_seconds:number; authors:string[]; kind:string;
  name:string; note:string; pages:string[]; parents:string[];
}
export const sharedVersionName=(sequence:number)=>tr('호스트 공유 버전 {0}',{0:sequence});
export interface Page {id:string; index:number; name:string; width:number; height:number}
export interface Change {id:string; pages:string[]; kind:string; authors:string[]; category:string}
export type Placement = Pick<Change,'id'|'pages'>;
export function placed<T extends Placement>(c:T,grants?:Record<string,string[]>):T {
  return c.pages.length || !grants?.[c.id] ? c : {...c,pages:grants[c.id]};
}
export interface Scope {document:string; object?:string; page?:string; version?:string}
export type Fields=Record<string,unknown>;
export async function history<T>(cmd:string, fields:Fields={}):Promise<T>{
  const {header}=await window.folio.request({...fields,cmd:'history.'+cmd});
  if(!header.ok)throw Object.assign(new Error(header.error||tr('요청을 완료할 수 없습니다.')), {reply:header});
  return header as T;
}
export const kindLabels=()=>({
  Save:tr('저장'),Auto:tr('자동 저장 버전'),Named:tr('이름 지정 버전'),Start:tr('협업 시작'),Close:tr('협업 종료'),
  Assignment:tr('할당'),Submit:tr('제출'),Approve:tr('승인'),Lock:tr('잠금'),Unlock:tr('잠금 해제'),Resolve:tr('충돌 해결 기록'),
  Restore:tr('복원'),Import:tr('가져오기'),Rollback:tr('이전 상태로 복원'),RecoverAssets:tr('자산 복구'),Release:tr('출고')
} as Record<string,string>);
export const category=(key:string)=>({Added:tr('추가됨'),Removed:tr('삭제됨'),Geometry:tr('위치 및 크기'),Text:tr('텍스트'),Image:tr('이미지'),Style:tr('스타일'),Other:tr('변경됨')} as Record<string,string>)[key]||key;
export function changeName(change:Change,label?:ObjectLabel) {
  const namedResource=change.kind==='PackagePart'||change.kind.endsWith('Style');
  return formatObject(label,namedResource?change.id:undefined);
}
export const pageName=(id:string,pages:readonly {id:string;name:string}[])=>pages.find(p=>p.id===id)?.name||id;
export const dateLimit=(day:string,end=false)=>day?Math.floor(new Date(day+(end?'T23:59:59':'T00:00:00')).getTime()/1000):undefined;
export function grouped<T>(values:T[],key:(v:T)=>string){
  const groups=new Map<string,T[]>();
  for(const v of values){const k=key(v);const group=groups.get(k);if(group)group.push(v);else groups.set(k,[v]);}
  return [...groups];
}
export function autoRuns(versions:Version[]){
  const runs:Version[][]=[];
  for(const v of versions){
    const last=runs[runs.length-1];
    if(v.kind==='Auto'&&last?.[0].kind==='Auto')last.push(v);else runs.push([v]);
  }
  return runs;
}

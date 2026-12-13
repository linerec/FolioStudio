import { useState } from 'react';
import { tr, useLanguage } from '../../i18n';
import { formatObject, useObjectLabels } from '../../ui/objectLabels';
import { CompareView } from './CompareView';
import { compare } from './Conflicts';
import { permissionLabel, query, type Assignment, type Preview } from './api';
import { useCollaboration } from './session';

type Choice = 'KeepHost' | 'AcceptIncoming' | 'KeepBoth';
interface Change {
  change: string; sender: string; time?: number; document: string; pages: string[];
  object: string; type: Assignment['permission']; kind: string; reason?: string;
  canApply: boolean; choices: Choice[]; decision?: Choice;
}

function state(item: Change) {
  if (item.decision) return item.decision === 'KeepHost' ? tr('호스트 버전 유지됨')
    : item.decision === 'KeepBoth' ? tr('두 버전 모두 보존됨') : tr('적용됨');
  switch (item.reason) {
    case 'waitingForAsset': return tr('자산을 기다리는 중');
    case 'readOnly': return tr('읽기 전용 프로젝트입니다.');
    case 'signature': return tr('변경의 서명을 확인할 수 없습니다.');
    case 'document': return tr('변경을 적용할 문서를 여십시오.');
    case 'validation': return tr('할당 범위 또는 변경 내용을 확인할 수 없습니다.');
  }
  switch (item.kind) {
    case 'Concurrent': return tr('충돌');
    case 'DeletedPage': return tr('삭제된 페이지');
    case 'DeletedObject': return tr('삭제된 개체');
    case 'Locked': return tr('잠김');
    case 'Already': return tr('동일한 버전');
    default: return tr('적용 가능');
  }
}

export function ArchiveReview({space}: {space:string}) {
  const room = useCollaboration();
  const locale = useLanguage() === 'ko' ? 'ko-KR' : 'en-US';
  const [list,setList] = useState<Change[]>([]);
  const [preview,setPreview] = useState<Change & Preview & {token:string}>();
  const labels = useObjectLabels(list.map(c=>c.object),room.view.document);
  const label = (item:Change) => formatObject(labels[item.object],item.object);
  async function load() {
    setPreview(undefined);
    setList((await query<{changes:Change[]}>('archive.list',{space})).changes);
  }
  async function inspect(change:string) {
    setPreview(undefined);
    setPreview(await query<Change & Preview & {token:string}>('archive.preview',{space,change}));
  }
  async function apply(choice:Choice) {
    if (!preview) return;
    await query('archive.apply',{space,change:preview.change,token:preview.token,choice});
    await load();
    if (room.snapshot) await room.refresh();
  }
  return <>
    <button onClick={()=>void room.run(load)}>{list.length ? tr('목록 새로 고침') : tr('변경 검토')}</button>
    {list.map(item=><div className="collab-row" key={item.change}>
      <span style={{overflowWrap:'anywhere'}}>{item.sender} · {item.time ? new Date(item.time*1000).toLocaleString(locale) : '—'} · {permissionLabel(item.type)}
        <br/>{item.document === room.view.document ? tr('현재 문서') : item.document} · {item.pages.map(id=>room.view.pages.find(p=>p.id===id)?.name||id).join(', ')} · {label(item)}
        <br/>{state(item)}</span>
      <button disabled={!item.canApply && item.reason!=='readOnly'} aria-pressed={preview?.change===item.change}
        onClick={()=>void room.run(()=>inspect(item.change))}>{tr('비교')}</button>
    </div>)}
    {preview && <><CompareView {...compare(preview,label(preview))}/>
      <div className="collab-row">
        <button disabled={!preview.choices.includes('KeepHost')} onClick={()=>void room.run(()=>apply('KeepHost'))}>{tr('호스트 버전 유지')}</button>
        <button disabled={!preview.choices.includes('KeepBoth')} onClick={()=>void room.run(()=>apply('KeepBoth'))}>{tr('두 버전 모두 보존')}</button>
        <button disabled={!preview.choices.includes('AcceptIncoming')} onClick={()=>void room.run(()=>apply('AcceptIncoming'))}>
          {preview.kind==='DeletedPage' ? tr('페이지 복원 및 변경 적용') : tr('참여자 버전 적용')}</button>
      </div></>}
  </>;
}

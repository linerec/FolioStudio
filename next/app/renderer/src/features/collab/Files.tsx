import { useEffect, useState } from 'react';
import { tr } from '../../i18n';
import { query } from './api';
import { ReceivedAgain } from './ReceivedAgain';
import { useCollaboration } from './session';

export type FileChange={document?:string;reference?:string;path?:string;state:string;action?:string;hash?:string;observedHash?:string;originalName?:string;unreadable?:boolean};
export function fileMessage(f:FileChange) {
  if(f.action==='restoredReadOnly')return tr('읽기 전용 자산이 수정되어 호스트 버전으로 되돌렸습니다.');
  if(f.unreadable)return tr('수정된 그림을 읽을 수 없습니다. 버전 기록에서 이전 버전을 복구하십시오.');
  switch(f.state) {
    case 'intact':return tr('자산이 연결되어 있습니다.');
    case 'restored':return tr('찾을 수 없는 자산 {0}개를 다른 사본에서 복구했습니다.',{0:1});
    case 'changed':return tr('연결된 이미지가 수정되었습니다.');
    case 'deletedIntentionally':return tr('이 자산 버전을 자동 복구에서 제외했습니다.');
    case 'missing':return tr('자산을 찾을 수 없습니다.');
    case 'diskFull':return tr('호스트 컴퓨터의 저장 공간이 부족해 파일을 받을 수 없습니다.');
    case 'syncConflictCopy':return tr('동기화로 생성된 충돌 사본을 확인하십시오.');
    case 'onlineOnly':return tr('온라인 전용 파일입니다.');
    default:return tr('프로젝트 파일의 변경 사항을 확인하십시오.');
  }
}
export function Files() {
  const r=useCollaboration(), s=r.snapshot?.status;
  const [files,setFiles]=useState<FileChange[]>([]), [offer,setOffer]=useState<FileChange|null>(null);
  const [showIntact,setShowIntact]=useState(false);
  const scan=async(recover=false)=>setFiles((await query<{files:FileChange[]}>(recover?'files.recover':'files.check')).files);
  useEffect(()=>{if(!s?.projectRestored)void scan().catch(e=>r.setNotice(String(e)));},[s?.projectRestored]);
  const merged=new Map([...r.fileEvents,...files].map(f=>[[f.document,f.reference||f.path].join('/'),f]));
  const visible=[...merged].filter(([,f])=>showIntact || f.state!=='intact');
  const changeRecovery=async(f:FileChange)=>{
    await query(f.state==='deletedIntentionally'?'files.undoDeletion':'files.markDeleted',{document:f.document,reference:f.reference,hash:f.hash});
    await scan();
  };
  const revert=async(f:FileChange)=>{
    await query('files.recover',{document:f.document,reference:f.reference,hash:f.hash,observedHash:f.observedHash});
    setOffer(null);await scan();r.setNotice(tr('호스트 버전으로 되돌렸습니다.'));
  };
  const sendVersion=async(f:FileChange)=>{
    const sent=await query<{queued?:boolean}>('assets.sendVersion',{document:f.document,reference:f.reference,observedHash:f.observedHash});
    setOffer(null);await scan();
    r.setNotice(sent.queued?tr('새 버전을 보낼 대기열에 넣었습니다. 연결되면 호스트에 보냅니다.'):tr('새 버전을 호스트에 보냈습니다. 할당된 프레임이 새 버전을 사용합니다.'));
  };
  return <>{s?.projectRestored?<p>{tr('프로젝트가 이전 상태로 복원된 것이 감지되었습니다. 참여자 사본에 있는 최신 변경을 검토하십시오.')}</p>:<>
    <div className="collab-row"><button onClick={()=>void r.run(()=>scan())}>{tr('파일 검사')}</button><button onClick={()=>void r.run(()=>scan(true))}>{tr('누락된 자산 복구')}</button></div>
    {s?.members&&<ReceivedAgain document={r.view.document} revision={s.revision}/>}
    <label><input type="checkbox" checked={showIntact} onChange={e=>setShowIntact(e.target.checked)}/>{tr('연결된 자산도 표시')}</label>
    {!s?.members&&!!r.view.missingFonts?.length&&<article><b>{tr('이 컴퓨터에 없는 글꼴')}</b><p>{tr('대체 글꼴로 표시되어 호스트와 줄바꿈이 다를 수 있습니다.')}</p><ul>{r.view.missingFonts.map(([family,style])=><li key={family+'\0'+style}>{family} {style}</li>)}</ul></article>}
    {visible.length===0&&<p>{tr('확인할 파일 변경 사항이 없습니다.')}</p>}
    {visible.filter(([,f])=>!offer||offer.document!==f.document||offer.reference!==f.reference).map(([key,f])=><article key={key}><b>{f.originalName||f.path||f.reference||f.document}</b>{f.originalName&&f.path&&<div>{tr('저장된 경로 {0}',{0:f.path})}</div>}<p>{fileMessage(f)}</p>
      {s?.members&&f.hash&&['intact','missing','restored','deletedIntentionally'].includes(f.state)&&<button onClick={()=>void r.run(()=>changeRecovery(f))}>{f.state==='deletedIntentionally'?tr('자동 복구 다시 허용'):tr('의도적으로 삭제함')}</button>}
      {s?.members&&f.unreadable&&f.observedHash&&<button disabled={r.busy} onClick={()=>void r.run(async()=>{
        await query('files.recover',{document:f.document,reference:f.reference,hash:f.hash,observedHash:f.observedHash});
        await scan();r.setNotice(tr('이전 자산 버전을 복구했습니다.'));
      })}>{tr('이전 자산 버전 복구')}</button>}
      {f.action==='offerNewVersion' &&f.observedHash&&<button onClick={()=>setOffer(f)}>{tr('변경된 자산 검토…')}</button>}</article>)}
    {offer&&<article aria-live="polite"><b>{offer.originalName||offer.path}</b><p>{tr('연결된 이미지가 수정되었습니다. 새 버전을 호스트에 보내시겠습니까?')}</p><p>{tr('새 버전은 이 문서에서 할당된 프레임에만 적용됩니다. 호스트 버전으로 되돌리면 이 컴퓨터의 파일이 교체됩니다.')}</p><div className="collab-actions"><button disabled={r.busy} onClick={()=>void r.run(()=>sendVersion(offer))}>{tr('새 버전 전송')}</button><button onClick={()=>setOffer(null)}>{tr('나중에')}</button><button className="danger" disabled={r.busy||!s?.connected} onClick={()=>void r.run(()=>revert(offer))}>{tr('호스트 버전으로 되돌리기')}</button></div></article>}</>}</>;
}

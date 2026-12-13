import { useEffect, useState } from 'react';
import { tr, useLanguage } from '../../i18n';
import { query, type Region } from './api';
import { useCollaboration } from './session';

export function serverState(value:string) {
  switch(value) {
    case 'online':return tr('온라인'); case 'busy':return tr('혼잡'); case 'maintenance':return tr('점검 중');
    case 'stopped':return tr('중지됨'); case 'noResponse':return tr('응답 없음'); case 'planned':return tr('준비 중');
    default:return tr('측정 전');
  }
}
export function Servers({opening=false}:{opening?:boolean}) {
  const r=useCollaboration(), lang=useLanguage(), status=r.snapshot?.status;
  const [region,setRegion]=useState(status?.region || ''),[confirm,setConfirm]=useState(false);
  useEffect(()=>{let live=true; if(!r.regions.length)void query<{regions:Region[]}>('servers.list').then(c=>{if(live)r.setRegions(c.regions);}).catch(e=>{if(live)r.setNotice(String(e));});return ()=>{live=false;};},[]);
  const selected=region||r.regions[0]?.id;
  const configured=r.regions.find(area=>area.id===selected)?.servers.filter(s=>s.endpoint)||[];
  const unavailable=configured.length>0 && configured.every(s=>['noResponse','stopped','maintenance'].includes(s.status?.measurement?.status.state||s.status?.availability||''));
  const [reopen,setReopen]=useState(false);
  async function open(create:boolean,rebuild=false) {
    await query(create?'space.create':'space.open',create?{region:selected,reopen:rebuild}:{});
    await r.refresh();r.setDialog(null);r.view.overview();
  }
  return <><table className="collab-servers"><thead><tr><th>{tr('지역')}</th><th>{tr('상태')}</th><th>{tr('지연 시간')}</th><th>{tr('부하')}</th><th>{tr('점검 공지')}</th></tr></thead><tbody>
    {r.regions.flatMap(area=>area.servers.map(s=>{const m=s.status?.measurement;
    const state=m?.status.state||s.status?.availability||(s.endpoint?'':'planned');
    return <tr key={area.id+'/'+s.id}><td><label><input type="radio" name="region" checked={selected===area.id} onChange={()=>{setRegion(area.id);setConfirm(false);}}/>{lang==='ko'?area.nameKo:area.nameEn}</label></td>
    <td><i data-state={state}/>{serverState(state)}</td><td>{m?tr('{0}ms',{0:m.medianMs}):'—'}</td><td>{m?m.status.loadPercent+'%':'—'}</td><td>{m?.status.notice||s.notice||'—'}</td></tr>;}))}</tbody></table>
    {unavailable&&<p role="status">{tr('이 지역의 공식 서버에 연결할 수 없습니다. 호스트에게 개인 서버 또는 직접 연결용 초대 링크를 요청하십시오.')}</p>}
    <div className="collab-row"><button onClick={()=>void r.run(async()=>r.setRegions((await query<{regions:Region[]}>('servers.refresh')).regions))}>{tr('서버 상태 새로 고침')}</button>
    {opening&&!status&&<><button disabled={!r.view.document||!selected} onClick={()=>void r.run(()=>open(true))}>{tr('협업 공간 만들기')}</button><button disabled={!r.view.document} onClick={()=>void r.run(()=>open(false))}>{tr('기존 협업 공간 열기')}</button></>}
    {opening&&!status&&<button disabled={!r.view.document||!selected} onClick={()=>setReopen(true)}>{tr('공간 다시 열기…')}</button>}
    {status?.members&&<button disabled={!selected||selected===status.region} onClick={()=>setConfirm(true)}>{tr('지역 변경…')}</button>}</div>
    {opening&&!status&&r.view.document&&<div className="collab-row"><button onClick={()=>r.setDialog({screen:'hostTransfer'})}>{tr('호스트 기기 이전…')}</button></div>}
    {reopen&&<div className="collab-confirm"><p>{tr('협업 기록을 잃은 프로젝트에 새 공간을 만듭니다. 페이지를 다시 할당하고 참여자를 초대하면 이전 작업 사본의 변경을 연결할 수 있습니다.')}</p>
      <div className="collab-actions"><button onClick={()=>setReopen(false)}>{tr('취소')}</button><button className="primary" onClick={()=>void r.run(()=>open(true,true))}>{tr('공간 다시 열기')}</button></div></div>}
    {confirm&&<div className="collab-confirm"><p>{tr('이 협업 공간의 연결 지역을 변경하시겠습니까?')}</p>
      <div className="collab-actions"><button onClick={()=>setConfirm(false)}>{tr('취소')}</button><button className="primary" onClick={()=>void r.run(async()=>{await query('space.moveRegion',{region:selected});await r.refresh();setConfirm(false);})}>{tr('지역 변경')}</button></div></div>}</>;
}

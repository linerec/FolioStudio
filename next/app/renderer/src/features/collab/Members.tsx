import { useState } from 'react';
import { tr } from '../../i18n';
import { query } from './api';
import { invitationLink } from './invite';
import { useCollaboration } from './session';

import { FollowButton } from './Overview';

export function Members() {
  const r = useCollaboration(), status = r.snapshot?.status;
  const [name,setName] = useState(''), [color,setColor] = useState('#39859b');
  const [secret,setSecret] = useState<{person:string; password:string}|null>(null);
  const [confirm,setConfirm] = useState('');
  const copy = async(value:string) => {await navigator.clipboard.writeText(value);r.setNotice(tr('클립보드에 복사했습니다.'));};
  function issue(person?:string) {return r.run(async()=>{
    const bytes = crypto.getRandomValues(new Uint8Array(18));
    const password = btoa(String.fromCharCode(...bytes));
    if(person) await query('member.resetPassword',{person,password});
    else person = (await query<{person:string}>('member.add',{name:name.trim(),color,password})).person;
    setSecret({person,password});setConfirm('');setName('');await r.refresh();
  });}
  return <><form onSubmit={e=>{e.preventDefault();void issue();}}>
    <div className="collab-row"><label>{tr('참여자 이름')}<input required value={name} onChange={e=>setName(e.target.value)}/></label>
    <label>{tr('표시 색상')}<input type="color" value={color} onChange={e=>setColor(e.target.value)}/></label>
    <button disabled={!name.trim()}>{tr('참여자 추가')}</button></div></form>
    <p>{tr('초대 링크와 접속 비밀번호는 서로 다른 경로로 보내십시오.')}</p>
    {Object.entries(status?.members || {}).map(([person,m])=><section key={person}>
      <h3><i style={{backgroundColor:m.color}}/>{m.name}</h3>
      {status?.loginLocks?.includes(person)&&<p role="alert">{tr('접속 인증이 여러 번 실패하여 이 참여자의 새 기기 연결이 일시적으로 차단되었습니다.')}</p>}
      {status?.blockedDevices?.filter(id=>status.devices?.[id]?.person===person).map(id=><p key={id} role="alert">{tr('권한을 벗어나거나 읽을 수 없는 변경이 반복되어 {0} 기기의 연결이 해제되었습니다.',{0:status.devices?.[id]?.name||m.name})}</p>)}
      <div className="collab-row"><button onClick={()=>void r.run(async()=>copy(invitationLink(await query('invite.create',{person}))))}>{tr('초대 링크 복사')}</button>
      {secret?.person===person && <button onClick={()=>void r.run(()=>copy(secret.password))}>{tr('접속 비밀번호 복사')}</button>}
      <button onClick={()=>setConfirm(person)}>{tr('비밀번호 재설정…')}</button></div>
      {confirm===person && <div className="collab-confirm"><p>{tr('{0}의 비밀번호를 재설정하면 이 참여자의 모든 기기 연결 권한이 해제됩니다. 다시 연결하려면 새 비밀번호가 필요합니다.',{0:m.name})}</p>
        <div className="collab-actions"><button onClick={()=>setConfirm('')}>{tr('취소')}</button><button className="danger" onClick={()=>void issue(person)}>{tr('비밀번호 재설정')}</button></div></div>}
      {r.snapshot?.positions.filter(p=>p.person===person).map(p=><FollowButton key={p.device} peer={p}/>)}
      <h4>{tr('등록된 기기')}</h4>{Object.entries(status?.devices || {}).filter(([,d])=>d.person===person && d.allowed).map(([device,d])=><div key={device} className="collab-row">
      <span>{d.name} · {d.os}</span><button onClick={()=>setConfirm(device)}>{tr('기기 등록 해제…')}</button>
      {confirm===device && <button className="danger" onClick={()=>void r.run(async()=>{await query('device.remove',{device});setConfirm('');await r.refresh();})}>{tr('기기 등록 해제 확인')}</button>}</div>)}
    </section>)}</>;
}

import { useRef, useState } from 'react';
import { tr } from '../../i18n';
import { query } from './api';
import { useCollaboration } from './session';

// Moving the host role to another device: the host exports its key here, and the new device imports it
// in the same dialog. The engine commands (host.exportKey / host.importKey) stay app-only for MCP.
export function HostTransfer() {
  const room=useCollaboration(), exporting=!!room.snapshot?.status.members;
  const [path,setPath]=useState(''), [password,setPassword]=useState(''), [repeat,setRepeat]=useState('');
  const picker=useRef<HTMLInputElement>(null);
  const title=exporting?tr('호스트 키 내보내기'):tr('호스트 키 가져오기');
  const mismatch=exporting && repeat!=='' && repeat!==password;
  const ready=!!path && !!password && (!exporting || repeat===password) && !room.busy;
  async function transfer() {
    await query(exporting?'host.exportKey':'host.importKey',{path,password});
    setPassword('');setRepeat('');
    if (exporting) room.clear();
    else await room.refresh();
    room.setDialog(null);
    room.setNotice(exporting?tr('호스트 키를 내보냈습니다. 프로젝트와 키 파일을 새 기기로 옮기십시오.'):tr('이 기기에서 협업 공간을 열었습니다.'));
  }
  return <form className="collab-host-transfer" onSubmit={e=>{e.preventDefault();if(ready)void room.run(transfer);}}>
    <p>{exporting
      ?tr('호스트 키를 내보내면 이 기기에서 호스트 운영이 종료됩니다. 새 기기에서 프로젝트를 열고 이 화면에서 호스트 키를 가져오십시오.')
      :tr('이전 호스트 기기에서 내보낸 호스트 키 파일을 가져와 이 기기에서 협업 공간을 엽니다.')}</p>
    <h4 className="collab-subhead">{title}</h4>
    <label>{tr('호스트 키 파일')}
      <span className="collab-row collab-path">
        <input value={path} readOnly={!exporting} onChange={e=>setPath(e.target.value)}/>
        {exporting
          ?<button type="button" onClick={()=>void room.run(async()=>{
            const folder=await window.folio.chooseFolder(tr('호스트 키를 보관할 폴더'));
            if(folder)setPath(folder+'/host-'+room.snapshot?.status.space+'.foliokey');
          })}>{tr('폴더 선택…')}</button>
          :<button type="button" onClick={()=>picker.current?.click()}>{tr('파일 선택…')}</button>}
      </span>
    </label>
    {!exporting&&<input ref={picker} type="file" accept=".foliokey" hidden
      onChange={e=>setPath(e.target.files?.[0]?window.folio.pathForFile(e.target.files[0]):'')}/>}
    <label>{tr('비밀번호')}<input type="password" autoComplete={exporting?'new-password':'off'} value={password} onChange={e=>setPassword(e.target.value)}/></label>
    {exporting&&<label>{tr('비밀번호 확인')}<input type="password" autoComplete="new-password" aria-invalid={mismatch} value={repeat} onChange={e=>setRepeat(e.target.value)}/></label>}
    {mismatch&&<p role="alert">{tr('비밀번호가 일치하지 않습니다.')}</p>}
    {exporting&&<p>{tr('프로젝트 폴더 밖에 키 파일을 보관하십시오.')}</p>}
    <div className="collab-actions"><button className={exporting?'danger':'primary'} disabled={!ready}>{title}</button></div>
  </form>;
}

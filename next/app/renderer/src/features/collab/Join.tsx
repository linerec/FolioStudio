import { useState } from 'react';
import { tr } from '../../i18n';
import { createProject, documentPath, projectInfo } from '../../project';
import { engine, query, type Status } from './api';
import { otherDevice } from './OpenAssignment';
import type { Presence } from './api';
import { version as appVersion } from '../../../../package.json';
import { parseInvitation } from './invite';
import { useCollaboration } from './session';

export function Join() {
  const room = useCollaboration();
  const [url,setUrl] = useState(room.dialog?.url || '');
  const [password,setPassword] = useState('');
  const [folder,setFolder] = useState('');
  let recommended: string | undefined;
  try { recommended=parseInvitation(url).appVersion; } catch { /* The user may still be typing the link. */ }
  async function join() {
    const invite = parseInvitation(url);
    const root = documentPath(folder, 'Folio-' + invite.space + '-' + invite.person);
    // The engine binds enrollment to an editable project. Reuse this invitation's project on return.
    if (!/^[0-9a-f]{32}$/.test(invite.person)) throw new Error(tr('초대 링크를 확인하고 다시 입력하십시오.'));
    let project;
    try { project = await projectInfo(root); }
    catch { await createProject(root,tr('작업 사본')); project = await projectInfo(root); }
    const normalize=(path:string)=>{
      const value=path.replaceAll('\\','/').replace(/^\/\/\?\//,'').replace(/\/+$/,'');
      return /^[A-Z]:\//i.test(value)?value.toLowerCase():value;
    };
    if(normalize(project.project.root)!==normalize(root))throw new Error(tr('작업 사본에는 별도의 프로젝트 폴더가 필요합니다.'));
    const entry = 'Session.folio';
    if (!project.tree.documents.some(d=>d.path===entry)) {
      await engine('documentNew',{project:root,document:entry,settings:{name:tr('작업 사본'),width:612,height:792,pages:1,facing:false,top:36,bottom:36,inside:36,outside:36,columns:1,gutter:12,bleed:[0,0,0,0],slug:[0,0,0,0]}});
    }
    await room.view.open(documentPath(root,entry));
    const opened = await engine<{folio?:{project:{id:string}}}>('info',{},'document');
    if (opened?.folio?.project.id!==project.project.id) throw new Error(tr('작업 사본 프로젝트를 열어야 합니다.'));
    const status = await query<Status>('join',{invite,...(password ? {password} : {})});
    setPassword('');
    await room.refresh();
    room.view.overview(); room.setDialog(null);
    const active=Object.entries(status.assignments||{}).filter(([,a])=>a.phase!=='Revoked');
    if(active.length===1 && status.connected){
      const [id,a]=active[0];
      const peers=await query<{positions:Presence[]}>('presence.list').catch(()=>null);
      if(peers && !otherDevice(a,peers.positions))await room.openAssignment(id,a,status.space);
    }
  }
  return <form onSubmit={e=>{e.preventDefault();void room.run(join);}}>
    <label>{tr('초대 링크')}<input autoFocus value={url} onChange={e=>setUrl(e.target.value)} autoComplete="off" spellCheck={false}/></label>
    {recommended && recommended!==appVersion && <p role="status">{tr('권장 Folio Studio 버전 {0} · 현재 버전 {1}',{0:recommended,1:appVersion})}</p>}
    <label>{tr('접속 비밀번호')}<input type="password" value={password} onChange={e=>setPassword(e.target.value)} autoComplete="off"/></label>
    <label>{tr('작업 사본 폴더')}<span className="collab-row"><input value={folder} onChange={e=>setFolder(e.target.value)}/><button type="button" onClick={()=>void room.run(async()=>{const path=await window.folio.chooseFolder(tr('작업 사본 폴더'));if(path)setFolder(path);})}>{tr('찾아보기…')}</button></span></label>
    <p>{tr('이 협업 공간의 호스트는 할당된 페이지의 작업 내용을 실시간으로 볼 수 있습니다.')}</p>
    <div className="collab-actions"><button className="primary" disabled={!url.trim() || !folder || !!room.snapshot}>{tr('협업 공간에 들어가기')}</button></div>
  </form>;
}

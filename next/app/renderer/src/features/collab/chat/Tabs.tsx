import { useEffect, useState, type ReactNode } from 'react';
import { tr } from '../../../i18n';
import { useCollaboration } from '../session';
import { query } from '../api';
import { useChannelsState, UnreadBadge } from './state';
import { personName, channelName, type Channel } from './types';
import { Thread } from './Thread';
import './chat.css';

function ChannelOptions({room}:{room:Channel}){
  const state=useChannelsState()!;
  const [error,setError]=useState('');
  const {snapshot}=useCollaboration();
  return <details className="team-settings"><summary>{tr('채널 설정')}</summary>
    <label><input type="checkbox" checked={!!state.settings?.enabled} disabled={!state.settings}
      onChange={e=>void state.configure(e.target.checked).catch(()=>setError(tr('설정을 저장하지 못했습니다.')))}/>{tr('데스크톱 알림 및 배지')}</label>
    <label><input type="checkbox" checked={!state.muted(room.room)} disabled={!state.settings}
      onChange={e=>void state.configure(e.target.checked,room.room).catch(()=>setError(tr('설정을 저장하지 못했습니다.')))}/>{tr('이 채널 알림')}</label>
    {room.self===room.host && !room.closed && !snapshot?.status.closed && room.members.filter(id=>id!==room.self).map(id=>
      <label key={id}><input type="checkbox" checked={!!room.restricted?.includes(id)} onChange={e=>void query('chat.restrict',{
        room:room.room,person:id,value:e.target.checked}).then(state.refresh).catch(()=>setError(tr('설정을 저장하지 못했습니다.')))}/>
        {tr('{0} 채팅 제한',{0:personName(room,id)})}</label>)}
    {error && <p role="alert">{error}</p>}
  </details>;
}
function Team(){
  const state=useChannelsState()!,{snapshot}=useCollaboration();
  const {activeRoom:id,selectRoom:select}=state;
  const [creating,setCreating]=useState(false),[title,setTitle]=useState('');
  const [members,setMembers]=useState<string[]>([]),[busy,setBusy]=useState(false),[error,setError]=useState('');
  useEffect(()=>{if(state.target)setCreating(false);},[state.target]);
  const room=state.rooms.find(r=>r.room===id);
  const status=snapshot?.status;
  async function create(){
    if(busy)return;
    setBusy(true);setError('');
    try{
      const result=await query<{room:string}>('chat.createRoom',{title:title.trim(),members});
      select(result.room);setCreating(false);setMembers([]);setTitle('');state.refresh();
    }catch{setError(tr('채널을 만들지 못했습니다.'));}finally{setBusy(false);}
  }
  return <section className="team-panel" aria-label={tr('팀 채팅')}>
    {room && !creating?<><header><button onClick={()=>select('')}>{tr('채널 목록')}</button><strong>{channelName(room)}</strong></header>
      <ChannelOptions key={'settings-'+id} room={room}/><Thread key={'thread-'+id} room={room} online={!!status?.members || !!status?.connected}
        closed={!!status?.closed || !!status?.projectRestored}/></>:
      <><header><strong>{tr('채널')}</strong>{status?.members && !status.closed && !creating && <button onClick={()=>setCreating(true)}>{tr('채널 만들기')}</button>}</header>
        {creating?<form onSubmit={e=>{e.preventDefault();void create();}}>
          <label>{tr('채널 이름')}<input value={title} maxLength={80} onChange={e=>setTitle(e.target.value)}/></label>
          {Object.entries(status?.members||{}).map(([key,person])=><label key={key}>
            <input type="checkbox" checked={members.includes(key)} onChange={e=>setMembers(e.target.checked?[...members,key]:members.filter(x=>x!==key))}/>{person.name}</label>)}
          <button disabled={busy || !title.trim() || !members.length}>{tr('만들기')}</button>
          <button type="button" onClick={()=>setCreating(false)}>{tr('취소')}</button></form>:
          <nav aria-label={tr('채널 목록')}>{state.rooms.map(r=><button className="team-channel" key={r.room} data-room={r.room}
            onClick={()=>select(r.room)}>{channelName(r)}<UnreadBadge count={r.unread}/></button>)}</nav>}
        {(error || state.error) && <p role="alert">{error || state.error}</p>}</>}
  </section>;
}
export function ChatTabs({children}:{children:ReactNode}){
  const state=useChannelsState(),team=!!state?.team,setTeam=state?.setTeam;
  useEffect(()=>{const open=()=>setTeam?.(false);window.addEventListener('folio-ai-ask',open);return ()=>window.removeEventListener('folio-ai-ask',open);},[setTeam]);
  if(!state?.space)return <>{children}</>;
  return <div className="team-tabs"><div role="tablist" aria-label={tr('대화')}>
    <button role="tab" aria-selected={!team} onClick={()=>setTeam?.(false)}>{tr('AI')}</button>
    <button role="tab" data-team-tab aria-selected={team} onClick={()=>setTeam?.(true)}>{tr('팀')}<UnreadBadge count={state.total}/></button></div>
    <div className="team-ai" hidden={team}>{children}</div>
    {team && <Team key={state.space}/>}</div>;
}

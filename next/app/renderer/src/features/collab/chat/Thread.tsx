import { useCallback, useEffect, useRef, useState } from 'react';
import { ChatInput } from '../../../ui/ChatInput';
import { tr } from '../../../i18n';
import { useCollaboration } from '../session';
import { permitted } from './target';
import { query } from '../api';
import { useDraftReferences } from './DraftReferences';
import { Messages } from './Messages';
import { personName, type Channel, type Message } from './types';
import { useChannelsState } from './state';

export function Thread({room,online,closed}:{room:Channel;online:boolean;closed:boolean}){
  const state=useChannelsState()!;
  const assignments=useCollaboration().snapshot?.assignments || {};
  const rights=JSON.stringify(Object.values(assignments).map(a=>[a.document,a.phase,a.pages,a.reference_pages]));
  const allowed=(m:Message)=>m.post.references?.every(ref=>permitted(ref,room.self===room.host,assignments))??true;
  const [posts,setPosts]=useState<Message[]>([]),[revision,setRevision]=useState(0);
  const [text,setText]=useState(''),[sending,setSending]=useState(false),[queued,setQueued]=useState(false);
  useEffect(()=>{
    const incoming=state.restoreDraft;
    if(incoming?.room===room.room){setText(s=>s?s+'\n'+incoming.text:incoming.text);state.setRestoreDraft(undefined);}
  },[state.restoreDraft,room.room]);
  const [error,setError]=useState(''),[choice,setChoice]=useState(0);
  const busy=useRef(false),draft=useRef<{key:string;request:string}|undefined>(undefined),lastSignal=useRef(0);
  const [loadError,setLoadError]=useState(false);
  const refresh=useCallback(()=>{setRevision(v=>v+1);state.refresh();},[state.refresh]);
  useEffect(()=>{
    let live=true;
    async function load(){
      const all:Message[]=[];
      let after=0;
      while(live){
        const batch=await query<{posts:Message[]}>('chat.list',{room:room.room,after});
        all.push(...batch.posts);
        if(batch.posts.length<100 || !online)break;
        const last=batch.posts[batch.posts.length-1].seq;
        if(last<=after)throw Error();
        after=last;
      }
      if(live){setPosts(all);setLoadError(false);}
    }
    void load().catch(()=>{if(live)setLoadError(true);});
    return ()=>{live=false;};
  },[room.room,room.sequence,online,revision,rights]);
  const locked=closed || room.closed || !!room.restricted?.includes(room.self);
  const area=useRef<HTMLTextAreaElement>(null);
  const refs=useDraftReferences(room.room,area,online,!locked && !sending,setText);
  const match=/(?:^|\s)@([^\s@]*)$/.exec(text);
  const options=match?room.members.filter(id=>id!==room.self && personName(room,id).toLowerCase().includes(match[1].toLowerCase())):[];
  const pick=(id:string)=>{setText(s=>s.replace(/@[^\s@]*$/,()=> '@'+personName(room,id)+' '));setChoice(0);};
  async function send(){
    if((!text.trim() && !refs.pending?.shareable && !refs.values(text).length) || busy.current || locked || refs.working || (refs.pending && !refs.pending.shareable))return;
    busy.current=true;setSending(true);setError('');
    const fields=refs.pending?{reference:refs.pending.reference,confirmed:true}:{references:refs.values(text)};
    const body=text.trim()?text:tr('문서 참조');
    const key=JSON.stringify([body,fields]);
    if(draft.current?.key!==key)draft.current={key,request:crypto.randomUUID().replace(/-/g,'')};
    try{
      const reply=await query<{queued?:boolean}>(refs.pending?'chat.shareImage':'chat.send',{room:room.room,text:body,...fields,request:draft.current.request});
      setQueued(!!reply.queued);setText('');refs.reset();draft.current=undefined;refresh();
      if(online)void query('chat.typing',{room:room.room,active:false}).catch(()=>{});
    }catch{setError(tr('메시지를 보내지 못했습니다. 다시 시도하십시오.'));}
    finally{busy.current=false;setSending(false);}
  }
  useEffect(()=>{if(online)setQueued(false);},[online,room.sequence]);
  return <>
    {loadError && <button onClick={refresh}>{tr('메시지 다시 불러오기')}</button>}
    <Messages room={room} posts={posts.filter(allowed)} online={online} disabled={closed || room.closed} refresh={refresh}/>
    {room.typing.length>0 && <small>{tr('{0} 입력 중…',{0:room.typing.map(id=>personName(room,id)).join(', ')})}</small>}
    {error && <p role="alert">{error}</p>}
    {queued && <p role="status">{tr('호스트가 연결되면 전달됩니다.')}</p>}
    {locked?<small>{closed || room.closed?tr('읽기 전용'):tr('채팅이 제한되었습니다.')}</small>:<div className="team-compose" onDrop={refs.drop} onDragOver={e=>{
      if(e.dataTransfer.types.some(t=>t==='application/x-folio-pages'||t==='folio/items'||t==='application/x-folio-selection'))e.preventDefault();
    }}>{refs.controls}
      {options.length>0 && <div role="listbox">{options.map((id,i)=><button key={id} role="option" aria-selected={choice===i} onClick={()=>pick(id)}>{personName(room,id)}</button>)}</div>}
      <ChatInput area={area} rows={3} aria-label={tr('메시지 작성')} placeholder={tr('메시지 작성')} value={text} disabled={sending}
        onChange={e=>{refs.edit(text,e.target.value,e.target.selectionStart);setText(e.target.value);setChoice(0);
          if(online && Date.now()-lastSignal.current>1800){lastSignal.current=Date.now();void query('chat.typing',{room:room.room,active:true}).catch(()=>{});}
        }} choose={options.length?delta=>setChoice(i=>(i+delta+options.length)%options.length):undefined}
        submit={()=>{if(options[choice])pick(options[choice]);else void send();}}/>
      <button className="team-send" disabled={sending || refs.working || (!!refs.pending && !refs.pending.shareable) || (!text.trim() && !refs.values(text).length && !refs.pending?.shareable)} onClick={()=>void send()}>{sending?tr('보내는 중…'):tr('보내기')}</button>
    </div>}
  </>;
}

import { useEffect, useRef, useState } from 'react';
import { tr } from '../../../i18n';
import { query } from '../api';
import { personName, type Channel, type Message } from './types';

import { useChannelsState } from './state';
import { SystemMessage } from './SystemMessage';
import { VersionLinks, useVersionLinks } from './versionLinks';
import { PostReferences } from './PostReferences';

// The server stores a high-water mark. Never acknowledge an unseen earlier post.
function useRead(room: Channel, posts: Message[], refresh:()=>void, online:boolean) {
  const root=useRef<HTMLDivElement>(null);
  const seen=useRef(new Set<number>()), sent=useRef(0), pending=useRef(false);
  useEffect(()=>{
    const list=root.current;
    if(!list || !room.unread || room.closed || !room.self)return;
    const doc=list.ownerDocument, win=doc.defaultView!;
    let scheduled=0, live=true;
    function inspect(){
      scheduled=0;
      if(!list || !doc.hasFocus() || doc.visibilityState!=='visible' || !list.getClientRects().length)return;
      const clip=list.getBoundingClientRect();
      const after=Math.max(sent.current,room.readThrough||0);
      const unread=posts.filter(m=>m.seq>after && m.post.actor!==room.self && m.post.text!==null);
      // Offline snapshots contain only the most recent 100 posts.
      if(!online && unread.length < room.unread && !sent.current)return;
      let through=0;
      for(const message of unread){
        const row=list.querySelector<HTMLElement>('[data-seq="'+message.seq+'"]');
        if(row){
          const r=row.getBoundingClientRect();
          const x=Math.max(clip.left,r.left,0)+2, y=Math.max(clip.top,r.top,0)+2;
          if(x<Math.min(r.right,clip.right,win.innerWidth) && y<Math.min(r.bottom,clip.bottom,win.innerHeight) &&
              row.contains(doc.elementFromPoint(x,y)))seen.current.add(message.seq);
        }
      }
      for(const m of unread){if(!seen.current.has(m.seq))break;through=m.seq;}
      if(!through || pending.current)return;
      pending.current=true;
      void query('chat.markRead',{room:room.room,post:through}).then(()=>{
        sent.current=through;for(const n of seen.current)if(n<=through)seen.current.delete(n);
        if(live)refresh();
      }).catch(()=>{}).finally(()=>{pending.current=false;});
    }
    const schedule=()=>{if(!scheduled)scheduled=win.requestAnimationFrame(inspect);};
    const observer=new ResizeObserver(schedule);observer.observe(list);
    schedule();win.addEventListener('focus',schedule);doc.addEventListener('visibilitychange',schedule);
    doc.addEventListener('scroll',schedule,true);
    return ()=>{live=false;observer.disconnect();win.cancelAnimationFrame(scheduled);win.removeEventListener('focus',schedule);
      doc.removeEventListener('visibilitychange',schedule);doc.removeEventListener('scroll',schedule,true);};
  },[room,posts,online,refresh]);
  return root;
}

export function Messages({room,posts,refresh,online,disabled}:{room:Channel;posts:Message[];refresh():void;online:boolean;disabled:boolean}){
  const links=useVersionLinks(posts,room.room);
  const root=useRead(room,posts,refresh,online);
  const target=useChannelsState()?.target,last=useRef(0);
  useEffect(()=>{
    if(!target || target.room!==room.room || target.token===last.current)return;
    const row=root.current?.querySelector('[data-seq="'+target.seq+'"]');
    if(row){row.scrollIntoView({block:'center'});last.current=target.token;}
  },[target,room.room,posts]);
  const [edit,setEdit]=useState<{seq:number;text:string}|null>(null),[error,setError]=useState('');
  async function action(command:string,post:number,fields:Record<string,unknown>={}){
    try{await query('chat.'+command,{room:room.room,post,...fields});setEdit(null);setError('');refresh();}
    catch{setError(tr('메시지를 변경할 수 없습니다.'));}
  }
  return <VersionLinks.Provider value={links}><div ref={root} className="team-stream" aria-label={tr('메시지')}>
    {error && <p role="alert">{error}</p>}
    {posts.map(({seq,post,unreadBy})=>{
      const mine=post.actor===room.self;
      const unread=unreadBy||[];
      const readers=room.members.filter(id=>id!==post.actor && !unread.includes(id)).map(id=>personName(room,id));
      return <article key={seq} data-seq={seq} className={mine?'team-mine':''}>
        <header><strong>{post.system?tr('시스템 메시지'):personName(room,post.actor)}</strong>
          {post.edited && <small>{tr('수정됨')}</small>}{post.pinned && <small>{tr('고정됨')}</small>}{post.resolved && <small>{tr('해결됨')}</small>}</header>
        {edit?.seq===seq?<form onSubmit={e=>{e.preventDefault();void action('edit',seq,{text:edit.text});}}>
          <textarea aria-label={tr('메시지 수정')} value={edit.text} onChange={e=>setEdit({seq,text:e.target.value})}/>
          <button disabled={!edit.text.trim()}>{tr('저장')}</button><button type="button" onClick={()=>setEdit(null)}>{tr('취소')}</button></form>:
          post.text===null?<small>{tr('삭제된 메시지')}</small>:post.system?<SystemMessage text={post.text}/>:<PostReferences room={room} seq={seq} post={post}/>}
        {mine && !post.system && post.text!==null && <small className="team-receipt" title={[
          tr('읽음: {0}',{0:readers.join(', ')||'—'}),tr('읽지 않음: {0}',{0:unread.map(id=>personName(room,id)).join(', ')||'—'})].join('\n')}>
          {unread.length?tr('보냄 · 읽지 않음 {0}',{0:unread.length}):tr('읽음')}</small>}
        {!disabled && online && post.text!==null && <details><summary>{tr('메시지 옵션')}</summary>
          {mine && !post.system && !room.restricted?.includes(room.self) && <button onClick={()=>setEdit({seq,text:post.text!})}>{tr('메시지 수정')}</button>}
          {(mine || room.self===room.host) && <button onClick={()=>void action('delete',seq)}>{tr('메시지 삭제')}</button>}
          <button onClick={()=>void action('pin',seq,{value:!post.pinned})}>{post.pinned?tr('고정 해제'):tr('메시지 고정')}</button>
          {post.pinned && <button onClick={()=>void action('resolve',seq,{value:!post.resolved})}>{post.resolved?tr('다시 열기'):tr('해결')}</button>}
        </details>}
      </article>;
    })}
  </div></VersionLinks.Provider>;
}

import { useEffect, useState, type ReactNode } from 'react';
import { createPortal } from 'react-dom';
import type { AppLayoutContext } from '../../../App';
import { findItem } from '../../../ui/overlay';
import { tr } from '../../../i18n';
import { query } from '../api';
import { useCollaboration } from '../session';
import { useChannelsState } from './state';
import { useSystemMessage } from './SystemMessage';
import { locate, permitted, type Location } from './target';
import type { Reference } from './references';
import type { Channel, Message } from './types';

type Canvas=Pick<AppLayoutContext,'doc'|'pageRev'|'selection'|'store'|'commands'>;
function OnPage({page,x,y,children}:{page:number;x:number;y:number;children:ReactNode}){
  const {view}=useCollaboration(),el=view.viewport.viewEl;
  const [sheet,setSheet]=useState<HTMLElement|null>(null);
  useEffect(()=>{
    if(!el)return;
    const update=()=>setSheet(el.querySelector<HTMLElement>('.page[data-page="'+page+'"]'));
    const observer=new MutationObserver(update);observer.observe(el,{subtree:true,childList:true});update();
    return ()=>observer.disconnect();
  },[el,page]);
  if(!sheet || sheet.dataset.page!==String(page) || !el?.contains(sheet))return null;
  return createPortal(<span className="team-map-point" style={{left:x+'%',top:y+'%'}} onPointerDown={e=>e.stopPropagation()} onMouseDown={e=>e.stopPropagation()}>{children}</span>,sheet);
}
function Pin({item,room,seq,canvas}:{item:Reference;room:Channel;seq:number;canvas:Canvas}){
  const {snapshot,view}=useCollaboration(),state=useChannelsState()!;
  const [pos,setPos]=useState<Location|null>(null);
  const assignments=snapshot?.assignments,host=room.self===room.host;
  const key=JSON.stringify([item,assignments]);
  const allowed=assignments && view.document===item.document && permitted(item,host,assignments);
  useEffect(()=>{
    let live=true;setPos(null);
    if(allowed && assignments && canvas.doc)void locate(item,canvas.doc,id=>permitted({...item,scope:[id]},host,assignments)).then(p=>{if(live)setPos(p);});
    return ()=>{live=false;};
  },[key,allowed,canvas.doc?.path,canvas.pageRev]);
  const pg=canvas.doc?.pages.find(p=>p.index===pos?.page);
  if(!allowed || !pos || !pg?.id || !permitted({...item,scope:[pg.id]},host,assignments!))return null;
  return <OnPage page={pg.index} x={100*(pos.bounds[0]+pos.bounds[2])/2/pg.width} y={100*(pos.bounds[1]+pos.bounds[3])/2/pg.height}>
    <button className="team-canvas-pin" title={tr('고정된 메시지 열기')} onClick={e=>{e.stopPropagation();state.openPost(room.room,seq);canvas.commands['ai.showComposer']?.run?.();}}>◆</button></OnPage>;
}
function SystemPin({text,open}:{text:string;open():void}){
  const {page,label}=useSystemMessage(text);
  return page?<OnPage page={page.index} x={50} y={5}><button className="team-canvas-pin" title={label} onClick={e=>{e.stopPropagation();open();}}>◆</button></OnPage>:null;
}
function RoomPins({room,canvas}:{room:Channel;canvas:Canvas}){
  const state=useChannelsState()!;
  const [posts,setPosts]=useState<Message[]>([]);
  const {snapshot}=useCollaboration(),rights=JSON.stringify(snapshot?.assignments);
  useEffect(()=>{
    let live=true;
    async function load(){
      const result:Message[]=[];
      for(let after=0;live;){
        const {posts:batch}=await query<{posts:Message[]}>('chat.list',{room:room.room,after,pinned:true});
        result.push(...batch);
        if(batch.length<100 || batch[batch.length-1].seq<=after)break;
        after=batch[batch.length-1].seq;
      }
      if(live)setPosts(result);
    }
    void load().catch(()=>{if(live)setPosts([]);});
    return ()=>{live=false;};
  },[room.room,room.sequence,rights]);
  return <>{posts.map(m=>m.post.system && m.post.text?<SystemPin key={m.seq} text={m.post.text} open={()=>{state.openPost(room.room,m.seq);canvas.commands['ai.showComposer']?.run?.();}}/>:(m.post.references||[]).map((ref,i)=><Pin key={m.seq+'/'+i} item={ref} room={room} seq={m.seq} canvas={canvas}/>))}</>;
}
export function CanvasPins({canvas}:{canvas:Canvas}){
  const state=useChannelsState(),{view}=useCollaboration();
  if(!state?.space || !canvas.doc)return null;
  const sel=canvas.selection[0],pg=canvas.doc.pages.find(p=>p.index===sel?.page);
  const box=sel && findItem(canvas.store.peek(sel.page),sel.id)?.item.bounds;
  return <>{state.rooms.map(room=><RoomPins key={state.space+room.room} room={room} canvas={canvas}/>)}
    {pg && box && view.document && <OnPage page={pg.index} x={100*box[2]/pg.width} y={100*box[1]/pg.height}>
      <button draggable className="team-ref-grip" title={tr('팀 채팅으로 끌기')} onDragStart={e=>{
        e.stopPropagation();e.dataTransfer.effectAllowed='copy';
        e.dataTransfer.setData('application/x-folio-selection',JSON.stringify({page:pg.id,document:view.document,ids:canvas.selection.filter(s=>s.page===pg.index).map(s=>s.id)}));
      }}>↗</button></OnPage>}</>;
}

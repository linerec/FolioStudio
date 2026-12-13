import { useContext, useEffect, useRef, useState } from 'react';
import { ChatChip } from '../../../ui/ChatChip';
import { tr } from '../../../i18n';
import { query } from '../api';
import { useCollaboration } from '../session';
import { ReferenceDocument, referenceLabel, type Reference } from './references';
import { collaborationDocumentPath } from '../Presence';
import { Arrow } from './Arrow';
import { locate, permitted, type Location } from './target';
import { Text } from './Text';
import type { Channel, Message } from './types';

function useThumbnail(room:string,post:number,hash:string,allowed:boolean){
  const [image,setImage]=useState<{hash:string;data:string}>();
  useEffect(()=>{
    if(!allowed || !hash)return;
    let live=true;
    void query<{png:string}>('chat.thumbnail',{room,post,hash}).then(r=>{if(live)setImage({hash,data:'data:image/png;base64,'+r.png});}).catch(()=>{});
    return ()=>{live=false;};
  },[room,post,hash,allowed]);
  return allowed && image?.hash===hash?image.data:undefined;
}
function Linked({room,seq,item,index,label,incoming,actor}:{actor:string;incoming:boolean;room:Channel;seq:number;item:Reference;index:number;label?:string}){
  const {view,snapshot,setNotice}=useCollaboration(),context=useContext(ReferenceDocument);
  const [hover,setHover]=useState(false),[fixed,setFixed]=useState(false),[loc,setLoc]=useState<Location|null>(null);
  const node=useRef<HTMLSpanElement>(null);
  const doc=context?.doc,allowed=!!snapshot && permitted(item,room.self===room.host,snapshot.assignments);
  const open=!!doc && allowed && item.document===view.document;
  const png=useThumbnail(room.room,seq,item.thumbnail,allowed);
  const [flash,setFlash]=useState(false),[preview,setPreview]=useState(false);
  const announced=useRef(false);
  useEffect(()=>{
    const el=node.current;
    if(!incoming || !open || !el || announced.current)return;
    const observer=new IntersectionObserver(rows=>{
      if(rows.some(r=>r.isIntersecting)){announced.current=true;setFlash(true);observer.disconnect();}
    },{root:el.closest('.team-stream')});
    observer.observe(el);return ()=>observer.disconnect();
  },[incoming,open]);
  useEffect(()=>{if(flash && loc){const t=setTimeout(()=>setFlash(false),850);return ()=>clearTimeout(t);}},[flash,loc]);
  const active=hover||fixed||flash, request=JSON.stringify(item);
  const assignments=snapshot?.assignments;
  const visible=JSON.stringify(Object.values(assignments||{}).map(a=>[a.document,a.phase,a.pages,a.reference_pages]));
  useEffect(()=>{
    if(!open || !active || !doc || !assignments)return;
    let live=true;setLoc(null);
    void locate(item,doc,id=>permitted({...item,scope:[id]},room.self===room.host,assignments)).then(next=>{if(live)setLoc(next);});
    return ()=>{live=false;};
  },[open,active,doc?.path,context?.revision,request,visible]);
  async function go(){
    if(!allowed || !snapshot || !assignments)return;
    if(item.document!==view.document){
      try{
        const path=await collaborationDocumentPath(room.self===room.host,item.document);
        window.dispatchEvent(new CustomEvent('folio-chat-navigate',{detail:{space:snapshot.status.space,item}}));
        await view.open(path);
      }catch{setNotice(tr('프로젝트에서 문서를 찾을 수 없습니다.'));}
      return;
    }
    if(!doc)return;
    const position=loc || await locate(item,doc,id=>permitted({...item,scope:[id]},room.self===room.host,assignments));
    if(position){view.viewport.scrollToTarget(position);setPreview(position.state!=='current');setFlash(true);}else setPreview(true);
  }
  const text=label||referenceLabel(item);
  return <span className="team-ref" ref={node} onMouseEnter={()=>setHover(true)} onMouseLeave={()=>setHover(false)}
    onFocus={()=>setHover(true)} onBlur={e=>{if(!e.currentTarget.contains(e.relatedTarget))setHover(false);}}>
    <ChatChip data-team-target={index} className={label?'team-word':''} png={label?undefined:png} onClick={()=>void go()} disabled={!allowed}
      title={allowed?text:tr('열람 권한이 없습니다.')}>{text}</ChatChip>
    {allowed && preview && png && <img src={png} alt={tr('공유된 이미지')}/>}
    {open && <button className="team-fix" aria-label={tr('화살표 고정')} aria-pressed={fixed} onClick={()=>setFixed(v=>!v)}>⌖</button>}
    {active && open && loc && node.current && view.viewport.viewEl && <Arrow source={node.current.firstElementChild as HTMLElement}
      view={view.viewport.viewEl} doc={doc!} location={loc} index={index} actor={actor} memberColor={room.colors?.[actor]} go={()=>void go()}/>}
  </span>;
}
export function PostReferences({room,seq,post}:{room:Channel;seq:number;post:Message['post']}){
  const text=post.text||'',items=post.references||[],png=useThumbnail(room.room,seq,post.image||'',!!post.image);
  const incoming=room.self!==post.actor && seq>(room.readThrough||0);
  const anchors=items.map((r,i)=>({r,i,a:r.anchor})).filter(v=>v.a && text.slice(v.a[0],v.a[1])===v.a[2]).sort((x,y)=>x.a![0]-y.a![0]);
  let end=0;const used=new Set<number>(),parts=[];
  for(const {r,i,a} of anchors){
    if(!a || a[0]<end)continue;
    parts.push(<Text key={'t'+i} value={text.slice(end,a[0])}/>,<Linked key={i} actor={post.actor} incoming={incoming} room={room} seq={seq} item={r} index={i} label={a[2]}/>);
    end=a[1];used.add(i);
  }
  return <><div className="team-text">{parts}<Text value={text.slice(end)}/></div>
    {items.map((r,i)=>!used.has(i) && <Linked key={i} actor={post.actor} incoming={incoming} room={room} seq={seq} item={r} index={i}/>)}
    {png && <img className="team-picture" src={png} alt={tr('공유된 이미지')}/>}</>;
}

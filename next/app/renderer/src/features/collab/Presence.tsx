import { useEffect, useRef, useState } from 'react';
import { textSelection, type PageInfo, type EditCommand } from '../../engine';
import { findItem, type Box, type PageItems } from '../../inspect';
import { tr } from '../../i18n';
import { documentPath, projectInfo } from '../../project';
import type { Ghost } from '../../ui/overlay';
import { engine, query, type Presence } from './api';
import { readSharedView, centerSharedView } from './viewport';
import { useCollaboration } from './session';

export function confirmParticipantEdit(commands:EditCommand[], selection:string[]) {
  return window.dispatchEvent(new CustomEvent('folio-before-collab-edit',{cancelable:true,detail:{commands,selection}}));
}
export async function collaborationDocumentPath(host:boolean,destination:string){
  if(!host)return (await query<{path:string}>('workingCopy.get',{document:destination})).path;
  const info=await engine<{folio:{project:{root:string}}}>('info',{},'document');
  const project=await projectInfo(info.folio.project.root);
  const entry=project.tree.documents.find(doc=>doc.id===destination);
  if(!entry)throw Error(tr('프로젝트에서 문서를 찾을 수 없습니다.'));
  return documentPath(project.project.root,entry.path);
}
export function PresenceNavigation() {
  const r=useCollaboration(), followed=r.snapshot?.positions.find(p=>p.following);
  const confirmed=useRef(new Set<string>()), view=useRef(r.view);
  view.current=r.view;
  const lastScale=useRef({device:'',actual:r.view.viewport.scale,requested:r.view.viewport.scale});
  const signal=followed?.position.viewport;
  const scale=r.view.viewport.scale;
  const destination=followed?.position.document;
  const host=!!r.snapshot?.status.members;
  useEffect(()=>{
    if(!destination||destination===r.view.document||!r.view.document)return;
    let cancelled=false;
    const switchDocument=async()=>{
      const path=await collaborationDocumentPath(host,destination);
      if(cancelled)return;
      await view.current.open(path);
      if(cancelled)return;
      const opened=await engine<{folio?:{document:{id:string}}}>('info',{},'document');
      if(opened.folio?.document.id!==destination)await query('presence.unfollow').then(r.refresh);
    };
    void switchDocument().catch(async err=>{
      if(cancelled)return;
      r.setNotice(String(err));
      await query('presence.unfollow').then(r.refresh).catch(()=>{});
    });
    return ()=>{cancelled=true;};
  },[destination,followed?.device,r.view.document,host]);
  useEffect(()=>{
    if(!followed){lastScale.current.device='';return;}
    const local=view.current, page=local.pages.find(p=>p.id===followed.position.page);
    if(!page||followed.position.document!==local.document)return;
    const last=lastScale.current;
    if(last.device===followed.device&&scale!==last.actual&&scale!==last.requested){
      void query('presence.unfollow').then(r.refresh).catch(err=>r.setNotice(String(err)));
      return;
    }
    const requested=signal?Math.min(40,Math.max(0.03,signal[2])):scale;
    lastScale.current={device:followed.device,actual:scale,requested};
    if(local.current!==page.index)local.go(page.index);
    if(!signal)return;
    if(scale!==requested){local.viewport.zoomTo(requested);return;}
    centerSharedView(local.viewport,page.index,signal);
  },[followed?.position.page,followed?.position.document,followed?.device,signal?.[0],signal?.[1],signal?.[2],scale]);
  useEffect(()=>{
    if(!followed)return;
    let stopped=false;
    const stop=(e:Event)=>{
      if(stopped||!(e.target instanceof Element)||!e.target.closest('.doc-col'))return;
      if(e instanceof KeyboardEvent&&!['PageUp','PageDown','Home','End','ArrowUp','ArrowDown'].includes(e.key))return;
      stopped=true;void query('presence.unfollow').then(r.refresh).catch(err=>r.setNotice(String(err)));
    };
    const canvas=view.current.viewport.viewRef.current;
    const pointer=(e:PointerEvent)=>{
      if(!canvas)return;
      const scrollbar=e.target===canvas&&(e.offsetX>=canvas.clientWidth||e.offsetY>=canvas.clientHeight);
      if(e.type==='pointerdown'?scrollbar:canvas.classList.contains('grabbing')&&e.buttons===1)stop(e);
    };
    const kinds=['wheel','touchmove','keydown'];
    for(const kind of kinds)window.addEventListener(kind,stop,{capture:true,passive:true});
    canvas?.addEventListener('pointerdown',pointer,true);
    canvas?.addEventListener('pointermove',pointer,true);
    return ()=>{
      for(const kind of kinds)window.removeEventListener(kind,stop,true);
      canvas?.removeEventListener('pointerdown',pointer,true);
      canvas?.removeEventListener('pointermove',pointer,true);
    };
  },[followed?.device]);
  const status=r.snapshot?.status;
  useEffect(()=>{
    if(!status?.members)return;
    const preflight=(e:Event)=>{
      const ownership=status.ownership?.[view.current.document]||{};
      const {commands,selection}=(e as CustomEvent<{commands:Record<string,unknown>[];selection:string[]}>).detail;
      const targets=commands.flatMap(c=>[c.id,c.object,c.frame,c.story,...(Array.isArray(c.ids)?c.ids:[])]).filter((x):x is string=>typeof x==='string');
      const owner=[...targets,...selection].map(id=>ownership[id]).find(Boolean);
      if(!owner)return;
      const key=status.space+'/'+owner;
      if(confirmed.current.has(key))return;
      if(window.confirm(tr('참여자에게 할당된 개체입니다. 변경 사항이 충돌할 수 있습니다. 편집하시겠습니까?')))confirmed.current.add(key);
      else e.preventDefault();
    };
    window.addEventListener('folio-before-collab-edit',preflight);
    return ()=>window.removeEventListener('folio-before-collab-edit',preflight);
  },[status]);
  return null;
}
function boxStyle(b:number[],scale:number) {
  return {left:b[0]*scale,top:b[1]*scale,width:Math.max(1,(b[2]-b[0])*scale),height:Math.max(1,(b[3]-b[1])*scale)};
}
function Peer({peer,items,page,scale}:{peer:Presence;items?:PageItems|null;page:PageInfo;scale:number}) {
  const pos=peer.position, frame=pos.object&&findItem(items,pos.object)?.item;
  const story=frame?frame.text?.story:undefined;
  const [caret,setCaret]=useState<Box|null>(null);
  useEffect(()=>{
    let live=true;setCaret(null);
    if(story&&pos.cursor!=null)void textSelection(story,pos.cursor,pos.cursor).then(v=>{
      if(live&&v.caret?.page===page.index&&v.caret.frame===pos.object)setCaret(v.caret.rect);
    }).catch(()=>{});
    return ()=>{live=false;};
  },[story,pos.object,pos.cursor,page.index]);
  const rect=pos.drag||(frame&&frame.bounds);
  if(!rect)return null;
  return <><div className="collab-peer" style={{...boxStyle(rect,scale),color:peer.color||undefined,borderStyle:pos.drag?'dashed':'solid'}}>
    <span>{peer.name||(peer.host?tr('호스트'):tr('참여자'))}</span></div>
    {caret&&<i className="collab-caret" style={{...boxStyle(caret,scale),backgroundColor:peer.color||undefined}}/>}</>;
}
export function PagePresence({page,scale,items,ghost}:{page:PageInfo;scale:number;items?:PageItems|null;ghost:Ghost|null}) {
  const r=useCollaboration(), s=r?.snapshot?.status, doc=r?.view.document, pageId=page.id;
  const a=Object.entries(r?.snapshot?.assignments||{}).filter(([,a])=>a.document===doc&&a.pages.includes(pageId||''));
  const readOnly=!!s&&!s.members&&(!a.some(([id,v])=>!['Locked','Complete','Revoked'].includes(v.phase)&&!s.locks?.some(l=>'Assignment'in l&&l.Assignment===id))||s.locks?.some(l=>'Page'in l&&l.Page.document===doc&&l.Page.page===pageId));
  const text=r?.view.text;
  const frame=text&&items?.items.find(i=>i.text?.story===text.story);
  const selected=frame||findItem(items,r?.view.selection[0]||'')?.item;
  const drag=selected&&ghost?.kind==='move'&&ghost.ids.includes(selected.id)?selected.bounds.map((v,i)=>v+(i%2?ghost.dy:ghost.dx)):undefined;
  const position=useRef({document:doc,page:pageId,object:selected?.id,cursor:frame?text?.end:undefined,drag});
  position.current={document:doc,page:pageId,object:selected?.id,cursor:frame?text?.end:undefined,drag};
  const viewport=useRef(r?.view.viewport);viewport.current=r?.view.viewport;
  const active=!!(s&&(s.members||s.connected)&&!s.closed&&doc&&pageId&&r.view.current===page.index);
  useEffect(()=>{
    if(!active)return;
    let sending=false, previous='', last=0;
    const tick=async()=>{
      const p={...position.current,viewport:viewport.current&&readSharedView(viewport.current,page.index)},key=JSON.stringify(p);
      if(sending||(key===previous&&Date.now()-last<3000))return;
      sending=true;previous=key;last=Date.now();
      try{await query('presence.update',{position:p});}catch{/* A page can leave the assignment while it is visible. */}
      finally{sending=false;}
    };
    void tick();const timer=window.setInterval(tick,160);return ()=>clearInterval(timer);
  },[active,doc,pageId]);
  if(!s)return null;
  return <div className="collab-layer">{readOnly&&<div className="collab-mask" aria-label={tr('읽기 전용')}/>}
    {!s.members&&!readOnly&&s.locks?.map(l=>{
      if(!('Object'in l)||l.Object.document!==doc)return null;
      const box=findItem(items,l.Object.id)?.item.bounds;
      return box&&<i key={l.Object.id} className="collab-mask" style={boxStyle(box,scale)} aria-label={tr('잠긴 개체')}/>;
    })}
    {r.snapshot!.positions.filter(p=>p.position.document===doc&&p.position.page===pageId).map(p=><Peer key={p.device} peer={p} items={items} page={page} scale={scale}/>)}</div>;
}

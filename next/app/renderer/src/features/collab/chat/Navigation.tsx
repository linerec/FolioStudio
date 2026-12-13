import { useEffect, useState } from 'react';
import type { DocumentSummary } from '../../../engine';
import { useCollaboration } from '../session';
import { locate, permitted } from './target';
import type { Reference } from './references';

type Destination={space:string;item:Reference};
export function ReferenceNavigation({doc}:{doc:DocumentSummary|null}){
  const {view,snapshot}=useCollaboration();
  const [next,setNext]=useState<Destination|null>(null);
  useEffect(()=>{
    const select=(e:Event)=>setNext((e as CustomEvent<Destination>).detail);
    window.addEventListener('folio-chat-navigate',select);
    return ()=>window.removeEventListener('folio-chat-navigate',select);
  },[]);
  useEffect(()=>{
    if(!next)return;
    const timer=window.setTimeout(()=>setNext(null),15000);
    return ()=>window.clearTimeout(timer);
  },[next]);
  const assignments=snapshot?.assignments,host=!!snapshot?.status.members;
  useEffect(()=>{
    if(!next || !doc || !assignments || !snapshot || snapshot.status.space!==next.space || next.item.document!==view.document)return;
    if(!permitted(next.item,host,assignments)){setNext(null);return;}
    let live=true;
    void locate(next.item,doc,id=>permitted({...next.item,scope:[id]},host,assignments)).then(position=>{
      if(live){if(position)view.viewport.scrollToTarget(position);setNext(null);}
    });
    return ()=>{live=false;};
  },[next,doc?.path,view.document,snapshot?.status.space,host,JSON.stringify(assignments)]);
  return null;
}

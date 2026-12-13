import { useContext, useEffect, useRef, useState, type DragEvent, type RefObject } from 'react';
import { ChatChip } from '../../../ui/ChatChip';
import { tr } from '../../../i18n';
import type { Spec } from '../../../ai/attachments';
import { query } from '../api';
import { useCollaboration } from '../session';
import { ReferenceDocument, referenceLabel, type Capture, type Reference } from './references';

import { linkDraft, moveAnchors, referenceNames } from './referenceText';

export function useDraftReferences(room:string,area:RefObject<HTMLTextAreaElement|null>,online:boolean,enabled:boolean,setText:(s:string)=>void){
  const context=useContext(ReferenceDocument);
  const {view}=useCollaboration();
  const [chips,setChips]=useState<Capture[]>([]),[pending,setPending]=useState<Capture|null>(null);
  const [armed,setArmed]=useState(false),[working,setWorking]=useState(false),[error,setError]=useState('');
  const inflight=useRef(false),generation=useRef(0),pick=useRef(context?.pick);pick.current=context?.pick;
  useEffect(()=>{return ()=>{generation.current++;};},[]);
  useEffect(()=>{if(armed){pick.current?.(true);return ()=>pick.current?.(false);}},[armed]);
  const available=!!context?.doc && online && enabled;
  async function capture(specs:Spec[]){
    if(!available || inflight.current || pending)return;
    const current=generation.current,input=area.current;
    if(!input)return;
    const {selectionStart:start,selectionEnd:end,value:before}=input;
    inflight.current=true;setWorking(true);setError('');
    try{
      const batch:Capture[]=[];
      for(const spec of specs.slice(0,16-chips.length)){
        const page=view.pages.find(p=>p.index===spec.page);
        if(!page)throw Error();
        const result=await query<Capture>('chat.capture',{room,document:view.document,page:page.id,spec});
        if(current!==generation.current)return;
        if(!result.shareable){setPending(result);break;}
        batch.push(result);
      }
      if(!batch.length)return;
      const linked=await linkDraft(before,start,end,await referenceNames(batch));
      if(current!==generation.current)return;
      if(area.current!==input || input.value!==before)throw Error();
      batch.forEach((c,i)=>{c.reference.anchor=linked.anchors[i];});
      setChips(prev=>[...moveAnchors(prev,before,linked.text,linked.caret),...batch]);
      setText(linked.text);
      requestAnimationFrame(()=>{
        if(area.current===input && input.value===linked.text){input.focus();input.setSelectionRange(linked.caret,linked.caret);}
      });
    }catch{if(current===generation.current)setError(tr('이 채널에서 해당 문서 참조를 공유할 수 없습니다.'));}
    finally{inflight.current=false;if(current===generation.current)setWorking(false);}
  }
  useEffect(()=>{
    const add=(e:Event)=>void capture((e as CustomEvent<Spec[]>).detail);
    const select=(e:Event)=>{
      if(!armed || !available)return;
      e.preventDefault();setArmed(false);
      const {page,region}= (e as CustomEvent<{page:number;region:number[]}>).detail;
      const [x,y,r,b]=region;
      const id=context?.objectAt(page,x,y);
      void capture([r-x>2 && b-y>2?{kind:'region',page,region}:id?{kind:'objects',page,ids:[id]}:{kind:'page',page}]);
    };
    window.addEventListener('folio-team-reference',add);window.addEventListener('folio-region-picked',select);
    return ()=>{window.removeEventListener('folio-team-reference',add);window.removeEventListener('folio-region-picked',select);};
  });
  function drop(e:DragEvent){
    if(!available)return;
    const pageData=e.dataTransfer.getData('application/x-folio-pages'),objects=e.dataTransfer.getData('folio/items');
    const selection=e.dataTransfer.getData('application/x-folio-selection');
    if(!pageData && !objects && !selection)return;
    e.preventDefault();e.stopPropagation();
    try{
      if(selection){
        const s=JSON.parse(selection),page=view.pages.find(p=>p.id===s.page);
        if(!page || s.document!==view.document || !Array.isArray(s.ids) || !s.ids.length || !s.ids.every((id:unknown)=>typeof id==='string'))throw Error();
        void capture([{kind:'objects',page:page.index,ids:s.ids}]);return;
      }
      const ids:unknown=JSON.parse(pageData||objects);
      if(!Array.isArray(ids)||!ids.every(id=>typeof id==='string'))throw Error();
      void capture(pageData?view.pages.filter(p=>ids.includes(p.id)).map(p=>({kind:'page',page:p.index})):
        [{kind:'objects',page:view.current,ids}]);
    }catch{setError(tr('문서 참조를 확인할 수 없습니다.'));}
  }
  function values(text:string):Reference[]{
    return chips.map(({reference:{anchor,...ref}})=>anchor && text.slice(anchor[0],anchor[1])===anchor[2]?{...ref,anchor}:ref);
  }
  const reset=()=>{setChips([]);setPending(null);setError('');setArmed(false);};
  const controls=<div className="team-refs">
    {chips.map((chip,i)=><span key={i}><ChatChip png={'data:image/png;base64,'+chip.png}
      onClick={()=>setChips(prev=>prev.map((c,index)=>{
        if(index!==i || !area.current)return c;const {selectionStart:a,selectionEnd:b,value}=area.current;
        return {...c,reference:{...c.reference,anchor:b>a?[a,b,value.slice(a,b)]:undefined}};
      }))} title={tr('선택한 단어에 연결')}>{chip.reference.anchor?.[2]||referenceLabel(chip.reference)}</ChatChip>
      <button aria-label={tr('첨부 제거')} onClick={()=>setChips(prev=>prev.filter((_,n)=>i!==n))}>×</button></span>)}
    <button type="button" data-team-pick aria-pressed={armed} disabled={!available||working||!!pending||chips.length>=16}
      onClick={()=>setArmed(v=>!v)}>{armed?tr('선택 취소'):tr('지면에서 가리키기')}</button>
    {pending && <div role="alert" className="team-confirm"><img src={'data:image/png;base64,'+pending.png} alt={tr('공유할 미리 보기')}/>
      <p>{tr('{0} 님에게 이 페이지의 열람 권한이 없습니다.',{0:pending.blocked.join(', ')})}</p>
      <button data-share-image onClick={()=>{setChips([]);setPending({...pending,shareable:true});}} disabled={pending.shareable}>
        {pending.shareable?tr('이미지만 공유하도록 선택됨'):tr('이미지만 공유')}</button>
      <button onClick={()=>setPending(null)}>{tr('취소')}</button></div>}
    {error && <p role="alert">{error}</p>}</div>;
  const edit=(before:string,after:string,caret:number)=>setChips(prev=>moveAnchors(prev,before,after,caret));
  return {values,controls,pending,working,drop,reset,edit};
}

import { ai } from '../../../ai/runtime';
import { textSelection, type DocumentSummary } from '../../../engine';
import type { Assignment } from '../api';
import { shownPoint } from '../../../ui/turned';
import { specOf, type Reference } from './references';

export type Location={page:number;bounds:number[];state:'current'|'changed'|'deleted'};
export function permitted(ref:Reference,host:boolean,assignments:Record<string,Assignment>){
  if(host)return true;
  const pages=new Set(Object.values(assignments).filter(a=>a.document===ref.document && a.phase!=='Complete' && a.phase!=='Revoked')
    .flatMap(a=>[...a.pages,...a.reference_pages]));
  return (ref.scope||[ref.page]).every(p=>pages.has(p));
}
export async function locate(ref:Reference,doc:DocumentSummary,visible:(id:string)=>boolean):Promise<Location|null>{
  const original=doc.pages.find(p=>p.id===ref.page);
  const candidates=typeof ref.target==='object'?[original,...doc.pages.filter(p=>p!==original)]:[original];
  for(const p of candidates){
    if(!p?.id || !visible(p.id))continue;
    try{
      const snapshot=await ai('aiContext',{...specOf(ref,p.index),document:ref.document,images:false});
      let bounds=snapshot.region||[0,0,p.width,p.height];
      if(typeof ref.target==='object' && 'Text' in ref.target){
        const {story,start,end}=ref.target.Text;
        const rects=(await textSelection(story,start,end)).rects.filter(r=>r.page===p.index);
        if(!rects.length || snapshot.text?.end!==end)continue;
        bounds=rects.reduce<number[]>(([left,top,right,bottom],{rect})=>[
          Math.min(left,rect[0]),Math.min(top,rect[1]),Math.max(right,rect[2]),Math.max(bottom,rect[3]),
        ],[...rects[0].rect]);
      }
      return {page:p.index,bounds,state:snapshot.structureHash===ref.fingerprint?'current':'changed'};
    }catch{/* An object may have moved to another visible page. */}
  }
  return original?{page:original.index,bounds:ref.bounds,state:'deleted'}:null;
}
export function screenBounds(view:HTMLElement,doc:DocumentSummary,loc:Location){
  const pg=doc.pages.find(p=>p.index===loc.page);
  const sheet=view.querySelector<HTMLElement>(`.page[data-page="${loc.page}"]`);
  if(!pg || !sheet)return;
  const turn=doc.pageSettings?.rotation?.[pg.spread],r=sheet.getBoundingClientRect();
  const scale=r.width/(turn===90||turn===270?pg.height:pg.width);
  const [x,y,right,bottom]=loc.bounds;
  const a=shownPoint(turn,pg.width,pg.height,[x,y]),b=shownPoint(turn,pg.width,pg.height,[right,bottom]);
  return new DOMRect(r.left+Math.min(a[0],b[0])*scale,r.top+Math.min(a[1],b[1])*scale,Math.abs(a[0]-b[0])*scale,Math.abs(a[1]-b[1])*scale);
}

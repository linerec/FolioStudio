import { useId, useLayoutEffect, useState } from 'react';
import { createPortal } from 'react-dom';
import type { DocumentSummary } from '../../../engine';
import { tr } from '../../../i18n';
import { screenBounds, type Location } from './target';

// Keep a member's references in the same color family across messages and windows.
function arrowColor(actor:string,index:number,memberColor?:string){
  const hash=Array.from(actor).reduce((n,c)=>(Math.imul(n,31)+c.charCodeAt(0))>>>0,0);
  const base=memberColor && /^#[\da-f]{6}$/i.test(memberColor)?memberColor:`hsl(${hash%360} 62% 43%)`;
  if(index===0)return base;
  const mix=index%2?'white':'black';
  return `color-mix(in srgb, ${base} ${83-Math.floor((index-1)/2)*6}%, ${mix})`;
}
const clamp=(n:number,lo:number,hi:number)=>Math.max(lo,Math.min(n,hi));
type Geometry={x:number;y:number;edge:number;endX:number;endY:number;outside:boolean;box:DOMRect;side:number};
export function Arrow({source,view,doc,location,index,actor,memberColor,go}:{actor:string;memberColor?:string;source:HTMLElement;view:HTMLElement;doc:DocumentSummary;location:Location;index:number;go():void}){
  const [g,setG]=useState<Geometry|null>(null),id=useId().replace(/[^a-z0-9_-]/gi,'');
  useLayoutEffect(()=>{
    const panel=source.closest('.team-panel'),stream=source.closest('.team-stream');
    if(!panel||!stream)return;
    let frame=0;
    function draw(){
      frame=0;
      const box=screenBounds(view,doc,location),word=source.getBoundingClientRect(),clip=stream!.getBoundingClientRect();
      if(!box || !word.width || word.bottom<=clip.top || word.top>=clip.bottom){setG(null);return;}
      const vp=view.getBoundingClientRect(),pane=panel!.getBoundingClientRect(),side=vp.left+vp.width/2>pane.left+pane.width/2?1:-1;
      const cx=box.left+box.width/2,cy=box.top+box.height/2;
      const endX=clamp(cx,vp.left+13,vp.right-13),endY=clamp(cy,vp.top+14,vp.bottom-14);
      setG({x:side===1?word.right:word.left,y:clamp(word.top+word.height/2,clip.top,clip.bottom),
        edge:side===1?pane.right+5:pane.left-5,endX,endY,outside:cx!==endX||cy!==endY,box,side});
    }
    const schedule=()=>{if(!frame)frame=requestAnimationFrame(draw);};
    const resize=new ResizeObserver(schedule);
    [view,source,panel,stream,...view.querySelectorAll('.spread,.page')].forEach(el=>resize.observe(el));
    draw();window.addEventListener('resize',schedule);document.addEventListener('scroll',schedule,true);
    return ()=>{cancelAnimationFrame(frame);resize.disconnect();window.removeEventListener('resize',schedule);document.removeEventListener('scroll',schedule,true);};
  },[source,view,doc,location]);
  if(!g)return null;
  const color=arrowColor(actor,index,memberColor),dy=g.endY-g.y;
  const bend=g.edge+g.side*Math.min(42,Math.abs(g.endX-g.edge)/2);
  const label=g.outside?tr('화면 밖 · 페이지 {0}',{0:location.page+1}):location.state==='deleted'?tr('삭제된 위치'):location.state==='changed'?tr('변경됨'):'';
  return createPortal(<svg aria-hidden className="team-arrow" data-state={location.state} data-outside={g.outside} data-end-x={g.endX} data-end-y={g.endY}>
    <defs><marker id={id} viewBox="0 0 10 10" refX="9" refY="5" markerWidth="6" markerHeight="6" orient="auto">
      <path className="team-arrow-tip" d="M0,0 L10,5 L0,10 z" fill={color}/></marker></defs>
    <path className="team-arrow-line" d={`M ${g.x} ${g.y} L ${g.edge} ${g.y} C ${bend} ${g.y} ${bend} ${g.y+dy*.8} ${g.endX} ${g.endY}`}
      pathLength="1" fill="none" stroke={color} strokeWidth="2" markerEnd={`url(#${id})`}/>
    {!g.outside && <rect x={g.box.x} y={g.box.y} width={g.box.width} height={g.box.height} fill="none" stroke={color}
      strokeDasharray={location.state==='deleted'?'4 3':undefined}/>}
    <g transform={`translate(${g.endX} ${g.endY-13})`} pointerEvents="all" onClick={go}><circle r="9" fill={color}/>
      <text y="4" textAnchor="middle" fill="white">{index+1}</text>{label && <text className="team-arrow-label" textAnchor={g.side===1?'end':'start'} y="26">{label}</text>}</g>
  </svg>,source.ownerDocument.body);
}

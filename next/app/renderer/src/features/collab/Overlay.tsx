import { useEffect, useRef, useState } from 'react';
import { tr } from '../../i18n';

export function Overlay({left,right}:{left:string;right:string}){
  const ref=useRef<HTMLCanvasElement>(null),[error,setError]=useState(false);
  useEffect(()=>{
    let live=true;setError(false);
    const read=async(src:string)=>{const img=new Image();img.src=src;await img.decode();return img;};
    Promise.all([read(left),read(right)]).then(images=>{
      const canvas=ref.current;if(!live||!canvas)return;
      canvas.width=Math.max(...images.map(i=>i.width));canvas.height=Math.max(...images.map(i=>i.height));
      const ctx=canvas.getContext('2d',{willReadFrequently:true})!;
      const [a,b]=images.map(img=>{ctx.fillStyle='white';ctx.fillRect(0,0,canvas.width,canvas.height);ctx.drawImage(img,0,0);return ctx.getImageData(0,0,canvas.width,canvas.height);});
      for(let i=0;i<b.data.length;i+=4){
        const old=a.data.subarray(i,i+3),next=b.data.subarray(i,i+3);
        if(old.every((v,j)=>Math.abs(v-next[j])<6))continue;
        const color=Math.min(...old)>246?[25,162,90]:Math.min(...next)>246?[218,65,62]:[226,173,22];
        b.data.set(color,i);
      }
      ctx.putImageData(b,0,0);
    }).catch(()=>{if(live)setError(true);});return ()=>{live=false;};
  },[left,right]);
  return <><p>{tr('추가 · 초록 / 삭제 · 빨강 / 변경 · 노랑')}</p>{error?<p role="alert">{tr('미리보기를 불러올 수 없습니다.')}</p>:<canvas style={{maxWidth:'100%',height:'auto'}} ref={ref} aria-label={tr('변경 사항 강조')}/>}</>;
}

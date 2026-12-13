import { useEffect, useState } from 'react';
import { query } from '../collab/api';
import type { Version } from './model';

type Archive = {versions:Version[];online:boolean};
export function useHostArchive(document:string,scope:string|undefined,connected:boolean,head:string|undefined,revision:number) {
  const key=JSON.stringify([document,scope,connected,head,revision]);
  const [result,setResult]=useState<{key:string;versions:Version[];error?:string}>();
  useEffect(()=>{
    if(!scope)return;
    let live=true;
    query<Archive>('history.list',{document,scope}).then(({versions})=>{
      if(live)setResult({key,versions});
    }).catch((e:Error)=>{if(live)setResult({key,versions:[],error:e.message});});
    return ()=>{live=false;};
  },[document,scope,key]);
  return result?.key===key?result:undefined;
}
export async function receiveVersion(version:Version|undefined,document:string,scope?:string){
  if(version?.host) await query('history.get',{document,scope,version:version.id});
}

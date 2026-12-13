import { createContext, useEffect, useState } from 'react';
import { query } from '../api';
import { useCollaboration } from '../session';
import { history, type Version } from '../../version-history/model';
import type { Message } from './types';

export const VersionLinks=createContext<ReadonlyMap<string,Version>>(new Map());
export function useVersionLinks(posts:Message[],room:string) {
  const {view,snapshot}=useCollaboration();
  const status=snapshot?.status;
  const references=posts.flatMap(({post})=>Array.from((post.text||'').matchAll(/folio-version:([\w-]+):[a-f0-9]{64}/gi),m=>[m[1],m[0]]));
  const documents=new Set(references.map(([document])=>document));
  const requests=[...documents].sort().flatMap(document=>{
    if(status?.members)return document===view.document?[[document,'']]:[];
    const scope=status?.historyScopes?.[document];
    return scope?[[document,scope]]:[];
  });
  const key=JSON.stringify([room,status?.space,requests,[...new Set(references.map(([,link])=>link))].sort(),status?.connected,
    requests.map(([document])=>status?.historyHeads?.[document]?.[1])]);
  const [result,setResult]=useState<{key:string;links:Map<string,Version>}>();
  useEffect(()=>{
    if(!requests.length)return;
    let live=true;
    const links=new Map<string,Version>();
    void Promise.allSettled(requests.map(async ([document,scope])=>{
      const reply=scope?await query<{versions:Version[]}>('history.list',{document,scope}):
        await history<{versions:Version[];participant:boolean}>('list');
      if('participant' in reply && reply.participant)return;
      for(const v of reply.versions)links.set('folio-version:'+document+':'+v.id,v);
    })).then(()=>{if(live)setResult({key,links});});
    return ()=>{live=false;};
  },[key]);
  return result?.key===key?result.links:new Map<string,Version>();
}

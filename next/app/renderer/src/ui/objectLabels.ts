import { useEffect, useState } from 'react';
import { tr } from '../i18n';
import { itemKindLabel } from './itemKind';

export type ObjectLabel = {kind:string;name?:string|null;pages:string[];detail?:string};
type Labels = Record<string,ObjectLabel>;

export async function objectLabels(ids:string[],previewSession?:string):Promise<Labels> {
  if(!ids.length)return {};
  const {header}=await window.folio.request({cmd:'objectLabels',ids:[...new Set(ids)],previewSession});
  if(!header.ok)throw Error(header.error);
  return header.labels;
}

export function formatObject(label?:ObjectLabel,fallback?:string) {
  if(!label)return fallback||tr('개체');
  const kind=label.kind==='page'?undefined:itemKindLabel(label.kind)||tr('개체');
  const page=label.pages.length?tr('{0}페이지',{0:label.pages.join(', ')}):undefined;
  return [kind,label.name,page,label.detail].filter(Boolean).join(' · ')||tr('페이지');
}

export function useObjectLabels(ids:string[],document:string,revision?:unknown) {
  const key=JSON.stringify([...new Set(ids)].sort());
  const [labels,setLabels]=useState<Labels>({});
  useEffect(()=>{
    let live=true;
    setLabels({});
    void objectLabels(JSON.parse(key)).then(result=>{if(live)setLabels(result);}).catch(()=>{});
    return ()=>{live=false;};
  },[document,key,revision]);
  return labels;
}

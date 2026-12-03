import type {ItemInfo, PageItems} from '../inspect';
import type {Target} from '../print';

import type {PageInfo} from '../engine';
import {tr} from '../i18n';
import {objectLabel} from './attachments';

export function changedLabel(pages:PageInfo[],id:string,itemAt:(page:number)=>ItemInfo|null|undefined) {
  const spread=pages.filter(p=>p.spread===id);
  if(spread.length){
    const number=[...new Set(pages.map(p=>p.spread))].indexOf(id)+1;
    const names=spread.map(p=>p.name || String(p.index+1));
    return spread.length===1 ? tr('펼침면 {0}({1}쪽)',{0:number,1:names[0]})
      : tr('펼침면 {0}({1}–{2}쪽)',{0:number,1:names[0],2:names.at(-1)!});
  }
  for(const page of pages){
    const label=tr('{0}쪽',{0:page.name || page.index+1});
    if(page.id===id)return label;
    const item=itemAt(page.index);
    if(item)return [objectLabel(item),label].join(' · ');
  }
}

type ChangedTarget = Target & {itemId?:string};

// A text edit reports a story ID. Every frame in that story can have reflowed.
export async function changeTargets(
  pages:readonly {index:number;id?:string|null;spread?:string}[],
  ids:readonly string[],
  load:(page:number)=>Promise<PageItems|null|undefined>,
  active:()=>boolean=()=>true,
):Promise<ChangedTarget[]> {
  const spreadPages=pages.filter(p=>p.spread && ids.includes(p.spread));
  const remaining=new Set(ids);
  for(const p of spreadPages)remaining.delete(p.spread!);
  const targets:ChangedTarget[]=spreadPages.map(p=>({page:p.index,bounds:null}));
  for(const page of pages){
    if(!active()||!remaining.size)break;
    if(page.id && remaining.delete(page.id))targets.push({page:page.index,bounds:null});
    if(!remaining.size)break;
    const items=await load(page.index);
    if(!items)continue;
    const visit=(list:ItemInfo[])=>{
      for(const item of list){
        if(remaining.delete(item.id) || (item.text && remaining.has(item.text.story)))
          targets.push({page:page.index,bounds:item.bounds,itemId:item.id});
        visit(item.children);
      }
    };
    visit(items.items);
    visit(items.masterItems);
  }
  return targets;
}

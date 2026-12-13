import { tr } from '../../../i18n';
import { formatObject, objectLabels } from '../../../ui/objectLabels';
import type { Capture, Reference } from './references';

type Anchor = NonNullable<Reference['anchor']>;
type LinkedDraft = {text:string;anchors:Anchor[];caret:number};

export async function referenceNames(batch:Capture[]) {
  const ids=(ref:Reference)=>typeof ref.target==='object'?
    ('Objects' in ref.target?ref.target.Objects:[ref.target.Text.story]):[];
  const labels=await objectLabels(batch.flatMap(({reference:r})=>[r.page,...ids(r)]));
  return batch.map(({reference:r})=>{
    const page=formatObject(labels[r.page],tr('페이지'));
    if(r.target==='Page')return page;
    if(r.target==='Area')return [tr('영역'),page].join(' · ');
    return ids(r).map(id=>formatObject(labels[id],page)).join(', ');
  });
}

export async function linkDraft(text:string,start:number,end:number,names:string[]):Promise<LinkedDraft>{
  const {header}=await window.folio.request({cmd:'chatReferenceDraft',text,start,end,names});
  if(!header.ok)throw Error(header.error);
  return header.draft;
}

// A reference survives edits before or after its word. Editing the word leaves its attachment.
export function moveAnchors(captures:Capture[],before:string,after:string,caret:number) {
  if(before===after)return captures;
  let start=0,oldEnd=before.length,newEnd=after.length;
  while(newEnd>caret && oldEnd>0 && before[oldEnd-1]===after[newEnd-1]){newEnd--;oldEnd--;}
  while(start<oldEnd && start<newEnd && before[start]===after[start])start++;
  const shift=newEnd-oldEnd;
  return captures.map(c=>{
    const a=c.reference.anchor;
    if(!a || a[1]<=start)return c;
    const anchor:Anchor|undefined=a[0]>=oldEnd?[a[0]+shift,a[1]+shift,a[2]]:undefined;
    return {...c,reference:{...c.reference,anchor}};
  });
}

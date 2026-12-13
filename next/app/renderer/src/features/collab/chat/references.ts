import { createContext } from 'react';
import type { DocumentSummary } from '../../../engine';
import type { Spec } from '../../../ai/attachments';
import { tr } from '../../../i18n';

export type Reference = {document:string;page:string;bounds:number[];target:'Page'|'Area'|{Objects:string[]}|{Text:{story:string;start:number;end:number}};
  fingerprint:string;thumbnail:string;scope?:string[];anchor?:[number,number,string]};
export type Capture = {reference:Reference;png:string;shareable:boolean;blocked:string[]};
export const ReferenceDocument=createContext<{
  doc:DocumentSummary|null; revision:unknown; pick(active:boolean):void; objectAt(page:number,x:number,y:number):string|undefined;
}|null>(null);
export function addReferences(specs:Spec[]){
  window.dispatchEvent(new CustomEvent('folio-team-reference',{detail:specs}));
}
export function specOf(ref:Reference,page:number):Spec{
  if(ref.target==='Page')return {kind:'page',page};
  if(ref.target==='Area')return {kind:'region',page,region:ref.bounds};
  return 'Objects' in ref.target?{kind:'objects',page,ids:ref.target.Objects}:{kind:'text',page,...ref.target.Text};
}
export function referenceLabel(ref:Reference){
  if(ref.target==='Page')return tr('페이지');
  if(ref.target==='Area')return tr('영역');
  return 'Objects' in ref.target?tr('개체'):tr('글 범위');
}

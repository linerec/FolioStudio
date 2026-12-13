import { ChangeList } from './ChangeList';
import { Overlay } from './Overlay';
import { useState } from 'react';
import { tr } from '../../i18n';

export interface ComparisonSide { label:string; image?:string; text?:string }
export interface ComparisonChange { name:string; before?:string; after?:string; pages?:string[]; authors?:string[]; words?:WordEdit[]; go?:()=>void }
export interface Comparison { left:ComparisonSide; right:ComparisonSide; base?:ComparisonSide; changes:ComparisonChange[]; words?:WordEdit[] }

export type WordEdit = {old_start:number; new_start:number; removed:string[]; inserted:string[]};

function WordChanges({before,edits}:{before:string;edits:WordEdit[]}) {
  const words = before.trim().split(/\s+/u);
  const segments = [];
  let cursor = 0;
  for (const edit of edits) {
    segments.push(words.slice(cursor,edit.old_start).join(' '),' ');
    if(edit.removed.length)segments.push(<del key={'old'+edit.old_start}>{edit.removed.join(' ')}</del>,' ');
    if(edit.inserted.length)segments.push(<ins key={'new'+edit.new_start}>{edit.inserted.join(' ')}</ins>,' ');
    cursor = edit.old_start + edit.removed.length;
  }
  return <p className="collab-words">{segments}{words.slice(cursor).join(' ')}</p>;
}
export function CompareView({left,right,base,changes,words}:Comparison) {
  const [mode,setMode]=useState('side'),[third,setThird]=useState(false);
  const figure=(side:ComparisonSide)=><figure key={side.label}><figcaption>{side.label}</figcaption>{side.image&&<img src={side.image} alt={side.label}/>}
    {side.text!==undefined&&<p>{side.text||tr('텍스트 없음')}</p>}</figure>;
  return <section className="collab-comparison"><div className="collab-row"><select aria-label={tr('비교 방식')} value={mode} onChange={e=>setMode(e.target.value)}>
    <option value="side">{tr('나란히 보기')}</option><option value="overlay" disabled={!left.image||!right.image}>{tr('겹쳐 보기')}</option><option value="list">{tr('변경 목록')}</option></select>
    {base&&<label><input type="checkbox" checked={third} onChange={e=>setThird(e.target.checked)}/>{tr('공통 원본')}</label>}</div>
    {mode==='side'&&<div className="collab-figures">{third&&base&&figure(base)}{figure(left)}{figure(right)}</div>}
    {mode==='overlay'&&left.image&&right.image&&<Overlay left={left.image} right={right.image}/>}
    {mode!=='side'&&third&&base&&figure(base)}
    {!!words?.length&&<WordChanges before={left.text||''} edits={words}/>}
    {mode==='list'&&<ChangeList changes={changes}/>}
  </section>;
}

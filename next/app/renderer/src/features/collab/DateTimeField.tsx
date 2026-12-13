import { useId, useState } from 'react';
import { tr, useLanguage } from '../../i18n';

type Props = {label:string; value:string; onChange:(value:string)=>void};

const two=(n:number|string)=>String(n).padStart(2,'0');
// Korean day periods (AM, PM) are part of the date format, not translatable text.
const AM_KO=String.fromCharCode(0xC624,0xC804), PM_KO=String.fromCharCode(0xC624,0xD6C4);
const KO_TIME=new RegExp(/^(\d{4})\s*\.\s*(\d{1,2})\s*\.\s*(\d{1,2})\.?\s+/.source+'('+AM_KO+'|'+PM_KO+')'+/\s*(\d{1,2}):(\d{2})$/.source);

/** A local date and time ("YYYY-MM-DDTHH:MM", as a datetime-local input) shown in Folio's language. */
export function formatDateTime(value:string, lang:string) {
  const m=/^(\d{4})-(\d{2})-(\d{2})T(\d{2}):(\d{2})/.exec(value);
  if(!m)return '';
  const [, year, month, day, hh, mm]=m, hour=+hh, h12=hour%12||12;
  return lang==='ko'
    ?`${year}. ${month}. ${day} ${hour<12?AM_KO:PM_KO} ${two(h12)}:${mm}`
    :`${month}/${day}/${year} ${two(h12)}:${mm} ${hour<12?'AM':'PM'}`;
}

/** Reads text typed in Folio's language back into "YYYY-MM-DDTHH:MM"; null when it is not a real time. */
export function parseDateTime(input:string, lang:string):string|null {
  const text=input.trim();
  const ko=KO_TIME.exec(text);
  const en=/^(\d{1,2})\/(\d{1,2})\/(\d{4}),?\s+(\d{1,2}):(\d{2})\s*([AaPp][Mm])$/.exec(text);
  const m=lang==='ko'?ko:en;
  if(!m)return null;
  const k=lang==='ko';
  const year=k?m[1]:m[3], month=k?m[2]:m[1], day=k?m[3]:m[2];
  const h=+(k?m[5]:m[4]), min=k?m[6]:m[5], pm=k?m[4]===PM_KO:m[6].toUpperCase()==='PM';
  if(h<1||h>12||+min>59)return null;
  const hour=(h%12)+(pm?12:0);
  const iso=`${year}-${two(month)}-${two(day)}`;
  const date=new Date(iso+'T00:00:00Z');
  if(!(+year>0) || !Number.isFinite(date.getTime()) || !date.toISOString().startsWith(iso+'T'))return null;
  return `${iso}T${two(hour)}:${min}`;
}

// The calendar button supplies the value; the text field shows and reads it in the app language,
// not in the language Chromium happens to run in.
export function DateTimeField({label,value,onChange}:Props) {
  const lang=useLanguage(), id=useId();
  const [draft,setDraft]=useState<{value:string;lang:string;text:string}>();
  const shown=draft?.value===value && draft.lang===lang?draft.text:formatDateTime(value,lang);
  function edit(input:string) {
    if(!input.trim()){setDraft(undefined);onChange('');return;}
    const parsed=parseDateTime(input,lang);
    if(parsed){setDraft({value:parsed,lang,text:input});onChange(parsed);return;}
    setDraft({value,lang,text:input});
  }
  return <div className="collab-field"><label htmlFor={id}>{label}</label><div className="collab-datetime">
    <input id={id} value={shown} placeholder={tr('연도. 월. 일 오전 시:분')} autoComplete="off"
      onChange={e=>edit(e.target.value)} onBlur={()=>setDraft(undefined)}/>
    <input type="datetime-local" value={value} aria-label={tr('{0} 달력',{0:label})}
      onChange={e=>{if(e.target.validity.valid){setDraft(undefined);onChange(e.target.value);}}}/>
  </div></div>;
}

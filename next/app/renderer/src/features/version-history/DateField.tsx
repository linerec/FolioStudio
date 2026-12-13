import { useId, useState } from 'react';
import { tr, useLanguage } from '../../i18n';

type Props = {label:string; value:string; onChange:(day:string)=>void; min?:string; max?:string};

// The calendar supplies an ISO day. The editable field follows the language selected in Folio.
export function DateField({label,value,onChange,min,max}:Props) {
  const lang=useLanguage(), id=useId();
  const [draft,setDraft]=useState<{value:string;lang:string;text:string}>();
  const parts=value.split('-');
  const displayed=value?(lang==='ko'?parts.join('. '):[parts[1],parts[2],parts[0]].join('/')):'';
  const text=draft?.value===value && draft.lang===lang?draft.text:displayed;
  const format=tr('연도. 월. 일');
  function edit(input:string) {
    if(!input.trim()){setDraft(undefined);onChange('');return;}
    const match=lang==='ko'?/^(\d{4})\s*\.\s*(\d{1,2})\s*\.\s*(\d{1,2})\.?$/.exec(input.trim())
      :/^(\d{1,2})\/(\d{1,2})\/(\d{4})$/.exec(input.trim());
    if(match){
      const [year,month,day]=lang==='ko'?match.slice(1):[match[3],match[1],match[2]];
      const iso=[year,month.padStart(2,'0'),day.padStart(2,'0')].join('-');
      const date=new Date(iso+'T00:00:00Z');
      if(+year>0 && Number.isFinite(date.getTime()) && date.toISOString().startsWith(iso+'T') &&
          (!min || iso>=min) && (!max || iso<=max)){
        setDraft({value:iso,lang,text:input});onChange(iso);return;
      }
    }
    setDraft({value,lang,text:input});
  }
  return <div><label htmlFor={id}>{label}</label><div className="vh-date">
    <input id={id} value={text} placeholder={format} onChange={e=>edit(e.target.value)}
      onBlur={()=>setDraft(undefined)} autoComplete="off"/>
    <input type="date" value={value} min={min||undefined} max={max||undefined}
      aria-label={tr('{0} 달력',{0:label})}
      onChange={e=>{if(e.target.validity.valid){setDraft(undefined);onChange(e.target.value);}}}/>
  </div></div>;
}

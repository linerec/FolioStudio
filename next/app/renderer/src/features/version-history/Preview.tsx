import { useEffect, useState } from 'react';
import { objectLabels } from '../../ui/objectLabels';
import { tr, useLanguage } from '../../i18n';
import { CompareView, type Comparison, type WordEdit } from '../collab/CompareView';
import { pageImage } from '../collab/pageImage';
import { receiveVersion } from './hostArchive';
import { changeName, category, placed, history, kindLabels, pageName, type Page, type Version, type Change } from './model';

type ImagePage={image?:string;pages:Page[];labels:Awaited<ReturnType<typeof objectLabels>>};
async function readPage(version:string,page:string,livePages:Page[],ids:string[],allowed?:string[]):Promise<ImagePage>{
  const session=version==='current'?undefined:await history<{previewSession:string;pages:Page[]}>('preview',{version});
  try{
    const pages=(session?.pages||livePages).filter(p=>!allowed||allowed.includes(p.id));
    const target=page?pages.find(p=>p.id===page):pages[0];
    return {image:target&&await pageImage(target,session?.previewSession),pages,labels:await objectLabels(ids,session?.previewSession)};
  }finally{if(session)await history('closePreview',{previewSession:session.previewSession});}
}
export type PreviewAction='restore'|'copy'|'name'|'release'|'reexport'|'exportExternal';
interface Props{
  document:string; archiveScope?:string;
  version:Version; versions:Version[]; pages:Page[]; initialPage?:string;grants?:Record<string,string[]>;allowed?:string[];
  writable:boolean; participant:boolean; request?:()=>void; act:(a:PreviewAction,pages?:Page[])=>void;
  go:(id:string,page:string,kind:string)=>void;
}
export function Preview({version:v,versions,pages,initialPage,allowed,grants,writable,participant,request,act,go,document,archiveScope}:Props){
  const lang=useLanguage(),[compare,setCompare]=useState(false),[other,setOther]=useState('current');
  const [page,setPage]=useState(initialPage||''),[pageOptions,setPageOptions]=useState<Page[]>([]);
  const [restorePages,setRestorePages]=useState<Page[]>([]);
  const [result,setResult]=useState<Comparison>(),[error,setError]=useState('');
  const [revision,setRevision]=useState(0);
  useEffect(()=>{
    let live=true;setResult(undefined);setError('');
    async function load(){
      await receiveVersion(v,document,archiveScope);
      if(compare)await receiveVersion(versions.find(r=>r.id===other),document,archiveScope);
      if(!live)return;
      const diff=compare?await history<{changes:{change:Change;words:WordEdit[]}[]}>('compare',{before:v.id,after:other}):undefined;
      if(!live)return;
      const ids=(diff?.changes||[]).map(d=>d.change.id);
      const left=await readPage(v.id,page,pages,ids,allowed);
      if(!live)return;
      const id=page||left.pages[0]?.id;
      const right=compare?await readPage(other,id||'',pages,ids,allowed):undefined;
      if(!live)return;
      const options=[...new Map([...left.pages,...right?.pages||[]].map(p=>[p.id,p])).values()];
      setPageOptions(options);setRestorePages(left.pages);
      setResult({left:{label:v.name||kindLabels()[v.kind],image:left.image,text:left.image?undefined:tr('이 버전에 없는 페이지입니다.')},
        right:{label:other==='current'?tr('현재 버전'):versions.find(r=>r.id===other)?.name||tr('비교 버전'),image:right?.image,text:right?.image?undefined:tr('이 버전에 없는 페이지입니다.')},
        changes:(diff?.changes||[]).map(d=>({...d,change:placed(d.change,grants)})).filter(d=>!allowed||d.change.pages.length>0&&d.change.pages.every(p=>allowed.includes(p))).map(({change:c,words})=>({
          name:category(c.category)+' · '+changeName(c,right?.labels[c.id]||left.labels[c.id]),pages:c.pages.map(id=>pageName(id,options)),authors:c.authors,words,
          go:c.kind!=='PackagePart'&&!c.kind.endsWith('Style')?()=>go(c.id,c.pages.find(p=>pages.some(s=>s.id===p))||'',c.kind):undefined
        }))});
    }
    void load().catch(e=>{if(live)setError(e.message);});
    return ()=>{live=false;};
  },[v.id,document,archiveScope,compare,other,page,revision,allowed?.join('/')]);
  return <><div className="vh-bar">{participant?<button disabled={!request} title={!request?tr('복원을 요청하려면 기록 패널에서 호스트 공유 버전을 선택하십시오.'):undefined} onClick={request}>{tr('채팅으로 복원 요청')}</button>:<>
    <button disabled={!writable||!result} onClick={()=>act('restore',restorePages)}>{tr('이 버전 복원')}</button>
    {v.externalArchive&&<button disabled={!writable} onClick={()=>act('exportExternal')}>{tr('외부 버전 원본 저장')}</button>}
    <button disabled={!writable||!!v.externalArchive&&!result} onClick={()=>act('copy')}>{tr('사본으로 저장')}</button></>}
    <button onClick={()=>{setOther('current');setCompare(true);}}>{tr('현재 버전과 비교')}</button>
    {!participant&&<button disabled={!writable} onClick={()=>act('name')}>{tr('버전 이름 지정')}</button>}
    {v.kind==='Release'&&!participant&&<button onClick={()=>act('reexport')}>{tr('다시 내보내기')}</button>}</div>
    <div className="vh-bar"><label>{tr('페이지')} <select value={page||pageOptions[0]?.id||''} onChange={e=>setPage(e.target.value)}>
      {pageOptions.map(p=><option key={p.id} value={p.id}>{p.name||p.id}</option>)}</select></label>
      {compare&&<label>{tr('비교 버전')} <select value={other} onChange={e=>setOther(e.target.value)}><option value="current">{tr('현재 버전')}</option>
        {versions.filter(r=>r.id!==v.id).map(r=><option key={r.id} value={r.id}>{r.name||kindLabels()[r.kind]} · {new Date(r.utc_seconds*1000).toLocaleString(lang)} · #{r.sequence}</option>)}</select></label>}</div>
    {error?<p role="alert">{v.externalArchive?tr('이 버전의 미리보기를 열 수 없습니다. 원본 파일을 저장할 수 있습니다.'):error} <button onClick={()=>setRevision(x=>x+1)}>{tr('다시 시도')}</button></p>:!result?<p>{tr('미리보기를 불러오는 중…')}</p>:compare?<CompareView {...result}/>:result.left.image?<img className="vh-page" alt={tr('버전 미리보기')} src={result.left.image}/>:<p>{result.left.text}</p>}</>;
}

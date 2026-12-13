import { createContext, useCallback, useContext, useEffect, useRef, useState } from 'react';
import { tr } from '../../i18n';
import { setKeptFrames } from './kept';
import { query, type Assignment, type Conflict, type Page, type Presence, type Status, type Submission } from './api';

export type Screen = 'space' | 'join' | 'members' | 'assign' | 'review' | 'conflicts' | 'servers' | 'diagnostics' | 'submit' | 'files' | 'hostTransfer';
export function showCollab(screen: Screen, id?: string) {
  window.dispatchEvent(new CustomEvent('folio-collab-dialog', {detail:{screen,id}}));
}
export type View = { splitThreads(document:string, edges:{frame:string;next:string}[]):Promise<boolean>; missingFonts?: [string,string][]; viewport:import('../../ui/docview-viewport').Viewport; document: string; pages: Page[]; current: number; selection: string[]; text?: {story:string;end:number}|null; open(path:string):Promise<unknown>; go(index:number):void; overview():void; conflicts():void };
type Snapshot = {status:Status; assignments:Record<string,Assignment>; conflicts:Record<string,Conflict>; submissions:Record<string,Submission>; positions:Presence[]};
export function useRoom(view: View) {
  const [snapshot,setSnapshot] = useState<Snapshot|null>(null);
  const [dialog,setDialog] = useState<{screen:Screen;id?:string;url?:string}|null>(null);
  const [notice,setNotice] = useState('');
  const [download,setDownload] = useState<{received:number;total:number}|null>(null);

  const [fileEvents,setFileEvents] = useState<import('./Files').FileChange[]>([]);
  const [regions,setRegions] = useState<import('./api').Region[]>([]);
  const [busy,setBusy] = useState(false);
  const running = useRef(false);
  const generation = useRef(0);
  const refresh = useCallback(async () => {
    const seq = ++generation.current;
    const status = await query<Status>('status');
    const host = !!status.members;
    const [assignments,conflicts,submissions,presence] = await Promise.all([
      host ? query<Record<string,Assignment>>('assignments') : status.assignments || {},
      host ? query<Record<string,Conflict>>('conflict.list') : {},
      host ? query<Record<string,Submission>>('submissions') : {},
      !host && (!status.connected || status.closed || status.projectRestored) ? {positions:[]} : query<{positions:Presence[]}>('presence.list').catch(()=>({positions:[]})),
    ]);
    if (generation.current===seq) {
      setSnapshot({status,assignments,conflicts,submissions,positions:presence.positions.filter(p=>!p.own)});
      setKeptFrames(host ? [] : Object.values(status.keptThreads || {}).flat());
    }
  },[]);
  const clear = useCallback(() => {generation.current++;setSnapshot(null);setKeptFrames([]);setFileEvents([]);setDownload(null);},[]);
  useEffect(() => {
    clear();
    if (view.document) void refresh().catch(()=>{});
    return () => { generation.current++; };
  },[view.document,refresh,clear]);
  const active = !!snapshot;
  useEffect(() => {
    if (!active) return;
    let timer: number;
    let disposed = false;
    const tick = async () => { try {await refresh();} catch (e) {if (!disposed) setNotice(String(e));}
      if (!disposed) timer = window.setTimeout(tick,1800); };
    timer = window.setTimeout(tick,1800);
    return () => {disposed=true; clearTimeout(timer);};
  },[active,refresh]);
  useEffect(() => {
    const show = (event: Event) => {
      const detail=(event as CustomEvent).detail;
      setNotice('');setDialog(detail);
      if(detail.screen==='space'||detail.screen==='files')void refresh().catch(()=>{});
    };
    let mounted = true;
    const take = async () => {const url = await window.folio.takeInvitation(); if (url && mounted) setDialog({screen:'join',url});};
    window.addEventListener('folio-collab-dialog',show);
    const off = window.folio.onEvent(raw => {
      if (raw.event==='collab.invitation') void take();
      if (raw.event==='collab.download.progress') {
        const p=raw as unknown as {finished?:boolean;received?:number;total?:number};
        if (p.finished) setDownload(null);
        else if (typeof p.received==='number' && typeof p.total==='number') setDownload({received:p.received,total:p.total});
      }
      if (raw.event==='collab.files.changed' || raw.event==='collab.files.restored') {
        const f=(raw as unknown as {file?:import('./Files').FileChange}).file;
        if(f)setFileEvents(old=>[...old.filter(x=>(x.reference||x.path)!==(f.reference||f.path)||x.document!==f.document),f]);

      }
      if (raw.event==='collab.assets.versionResult') {
        const result=raw as unknown as {document:string;reference:string;accepted:boolean;observedHash:string};
        setFileEvents(old=>old.filter(f=>f.document!==result.document || f.reference!==result.reference
          || f.observedHash!==result.observedHash));
        if (result.document===view.document) setNotice(result.accepted
          ? tr('호스트가 새 이미지 버전을 수락했습니다.')
          : tr('호스트가 새 이미지 버전을 거절했습니다. 기존 연결을 유지합니다.'));
        void refresh().catch(()=>{});
      }
      if (raw.event==='collab.layout.changed') {
        const change=raw as unknown as {document:string;parent:boolean;overset:boolean;keptOverflow?:number};
        if(change.document===view.document)setNotice(change.keptOverflow
          ? tr('호스트 문서에서 이 글이 할당 프레임을 넘칩니다({0}줄).',{0:change.keptOverflow})
          : change.overset
          ? tr('공유 레이아웃 변경으로 넘친 텍스트가 달라졌습니다. 텍스트 프레임을 확인하십시오.')
          : tr('호스트가 부모 페이지를 변경했습니다. 적용된 페이지를 확인하십시오.'));
      }
      if (raw.event==='collab.assignment.overdue') setNotice(tr('할당의 마감일이 지났습니다.'));
    });
    void take();
    return () => {mounted=false;off();window.removeEventListener('folio-collab-dialog',show);};
  },[view.document]);
  const run = async (fn:()=>Promise<void>) => {
    if (running.current) return;
    running.current=true; setBusy(true);setNotice('');
    try { await fn(); } catch(e) {setNotice(e instanceof Error ? e.message : String(e));}
    finally {running.current=false;setBusy(false);}
  };
  useEffect(()=>{if(active)void query<{regions:import('./api').Region[]}>('servers.list').then(v=>setRegions(v.regions)).catch(()=>{});},[active]);
  const destination=useRef<{space?:string;id:string;document:string}|undefined>(undefined);
  const openAssignment=async(id:string,a:Assignment,space=snapshot?.status.space)=>{
    destination.current=undefined;
    if(view.document===a.document){
      const page=view.pages.find(p=>a.pages.includes(p.id));
      if(!page)throw new Error(tr('작업 사본에서 할당된 페이지를 찾을 수 없습니다.'));
      view.go(page.index);setDialog(null);return;
    }
    const copy=await query<{path:string}>('workingCopy.get',{document:a.document});
    destination.current={space,id,document:a.document};
    try{await view.open(copy.path);}
    catch(e){destination.current=undefined;throw e;}
  };
  useEffect(()=>{
    const target=destination.current;
    if(!target || !snapshot || target.document!==view.document)return;
    destination.current=undefined;
    const a=snapshot.assignments[target.id];
    if(target.space!==snapshot.status.space || !a || a.phase==='Revoked')return;
    const page=view.pages.find(p=>a.pages.includes(p.id));
    if(page){view.go(page.index);setDialog(null);}
    else setNotice(tr('작업 사본에서 할당된 페이지를 찾을 수 없습니다.'));
  },[snapshot,view.document,view.pages]);
  const restored=fileEvents.filter(f=>f.state==='restored').length;
  const fileNotice=restored?tr('찾을 수 없는 자산 {0}개를 다른 사본에서 복구했습니다.',{0:restored}):fileEvents.length?tr('프로젝트 파일의 변경 사항을 확인하십시오.'):'';
  return {view,openAssignment,snapshot,dialog,setDialog,notice,setNotice,fileNotice,fileEvents,download,regions,setRegions,busy,run,refresh,clear};
}
export const RoomContext = createContext<ReturnType<typeof useRoom>|null>(null);
export function useCollaboration() {return useContext(RoomContext)!;}

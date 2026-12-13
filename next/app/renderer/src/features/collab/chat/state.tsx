import { createContext, useCallback, useContext, useEffect, useRef, useState, type ReactNode } from 'react';
import { query } from '../api';
import { useCollaboration } from '../session';
import { channelName, personName, type Channel, type Message } from './types';
import { tr } from '../../../i18n';

import english from '../../../i18n/messages.en';

const hostNames=['Host',...Object.keys(english).filter(key=>english[key as keyof typeof english]==='Host')];
function useChannels(space: string) {
  const [result,setResult] = useState<{space:string;rooms:Channel[]}>({space:'',rooms:[]});
  const rooms=result.space===space?result.rooms:[];
  const [target,setTarget]=useState<{room:string;seq:number;token:number}>();
  const [restoreDraft,setRestoreDraft]=useState<{room:string;text:string}>();
  const [activeRoom,setActiveRoom]=useState('');
  const [team,setTeam]=useState(false);
  const selectRoom=(room:string)=>{setTarget(undefined);setActiveRoom(room);};
  const openPost=(room:string,seq:number)=>{
    setActiveRoom(room);setTeam(true);setTarget(prior=>({room,seq,token:(prior?.token||0)+1}));
  };
  const [error,setError] = useState('');
  const [revision,setRevision] = useState(0);
  const refresh = useCallback(() => setRevision(v=>v+1),[]);
  const [settings,setSettings] = useState<{enabled:boolean; muted: Record<string,boolean>}>();
  useEffect(()=>{
    let live = true;
    window.folio.settings().then(s=>{if(live)setSettings({enabled:s.chatNotifications !== false, muted:s.mutedChannels || {}});}).catch(()=>{});
    return ()=>{live=false;};
  },[]);
  async function configure(enabled: boolean, room?: string) {
    if (!settings) return;
    const key = space + '/' + room;
    const next = room ? { mutedChannels: {...settings.muted, [key]:!enabled} } : {chatNotifications:enabled};
    const s = await window.folio.saveSettings(next);
    setSettings({enabled:s.chatNotifications !== false, muted:s.mutedChannels || {}});
  }
  useEffect(()=>{
    if (!space) return;
    let live=true, timer=0;
    async function load() {
      try {
        const rows = await query<Channel[]>('chat.rooms');
        if(live){setResult({space,rooms:Array.isArray(rows)?rows:[]});setError('');}
      } catch {if(live)setError(tr('채널 목록을 불러올 수 없습니다.'));}
      if(live)timer=window.setTimeout(load,1250);
    }
    void load();
    return ()=>{live=false;clearTimeout(timer);};
  },[space,revision]);
  const muted = (room: string) => !!settings?.muted[space+'/'+room];
  const total = rooms.reduce((n,r)=>n+r.unread,0);
  const badge = settings?.enabled ? rooms.reduce((n,r)=>n+(muted(r.room)?0:r.unread),0) : 0;
  useEffect(()=>{
    if(space)void window.folio.chatIndicator(badge);
  },[space,badge]);
  useEffect(()=>()=>{if(space)void window.folio.chatIndicator(0);},[space]);
  const previous=useRef<Map<string,number>|null>(null);
  const current=useRef({rooms,settings,badge,space});
  current.current={rooms,settings,badge,space};
  useEffect(()=>()=>{current.current={...current.current,space:''};},[]);
  useEffect(()=>{
    if(result.space!==space || !space)return;
    const prior=previous.current;
    previous.current=new Map(rooms.map(r=>[r.room,r.sequence]));
    if(!prior || !settings?.enabled)return;
    for(const room of rooms){
      const after=prior.get(room.room)??0;
      if(!room.unread || muted(room.room) || room.sequence<=after)continue;
      void (async()=>{
        let cursor=after,latest:Message|undefined,mention:Message|undefined;
        const names=room.self===room.host?hostNames:[personName(room,room.self)];
        while(cursor<room.sequence){
          const {posts}=await query<{posts:Message[]}>('chat.list',{room:room.room,after:cursor});
          for(const m of posts){
            if(m.seq>room.sequence || m.seq<=(room.readThrough||0) || m.post.actor===room.self || !m.post.text)continue;
            latest=m;
            if(!m.post.system && names.some(n=>m.post.text!.includes('@'+n)))mention=m;
          }
          if(posts.length<100 || posts[posts.length-1].seq<=cursor)break;
          cursor=posts[posts.length-1].seq;
        }
        const c=current.current;
        if(!latest || c.space!==space || !c.settings?.enabled || c.settings.muted[space+'/'+room.room] || !c.rooms.find(r=>r.room===room.room)?.unread)return;
        await window.folio.chatIndicator(c.badge,channelName(room),mention?tr('{0}님이 회원님을 언급했습니다.',{0:personName(room,mention.post.actor)}):tr('새 팀 메시지가 있습니다.'));
      })().catch(()=>{});
    }
  },[result,space,settings,badge]);
  return {restoreDraft,setRestoreDraft,target,openPost,activeRoom,selectRoom,team,setTeam,space,rooms,total,error,settings,muted,configure,refresh};
}
const Context=createContext<ReturnType<typeof useChannels>|null>(null);
function Scope({space,children}:{space:string;children:ReactNode}){
  const state=useChannels(space);
  return <Context.Provider value={state}>{children}</Context.Provider>;
}
export function ChatProvider({children}:{children:ReactNode}){
  const status=useCollaboration().snapshot?.status;
  const space=status?.space || '';
  return <Scope key={space} space={space}>{children}</Scope>;
}
export function useChannelsState(){return useContext(Context);}
export function UnreadBadge({count}:{count:number}){
  return count>0 ? <span className="team-badge" aria-label={tr('읽지 않은 메시지 {0}개',{0:count})}>{count}</span> : null;
}
export function SidebarUnread(){return <UnreadBadge count={useChannelsState()?.total || 0}/>;}

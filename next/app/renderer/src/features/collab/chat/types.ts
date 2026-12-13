import { tr } from '../../../i18n';

export type Channel = {
  room: string; title?: string; self: string; host: string; names?: Record<string,string>; colors?: Record<string,string>;
  members: string[]; readThrough?: number; sequence: number; closed: boolean;
  unread: number; typing: string[]; restricted?: string[];
};
export type Message = {
  seq: number; unreadBy: string[]; post: {
    actor: string; text: string|null; time: number; edited: boolean;
    references?:import('./references').Reference[]; image?:string;
    system: boolean; pinned: boolean; resolved: boolean;
  };
};
export function personName(channel: Channel, person: string) {
  return person === channel.host ? tr('호스트') : channel.names?.[person] || tr('참여자');
}
export function channelName(channel: Channel) {
  return channel.title || channel.members.filter(id => id !== channel.self).map(id => personName(channel,id)).join(', ') || tr('채널');
}

import { tr } from '../../i18n';

const required = ['spaceBytes', 'person', 'region', 'ticket', 'hostFingerprint', 'hostExchange', 'hostSigning'] as const;
const routes = ['office', 'direct'] as const;
export function invitationLink(invite: Record<string, string>) {
  const url = new URL(invite.url);
  const fields = new URLSearchParams();
  for (const k of [...required,...routes,'appVersion']) if (invite[k]) fields.set(k,invite[k]);
  url.hash = fields.toString();
  parseInvitation(url.href);
  return url.href;
}
export function parseInvitation(input: string): Record<string,string> {
  const invalid = () => new Error(tr('초대 링크를 확인하고 다시 입력하십시오.'));
  let url: URL;
  try { url = new URL(input.trim()); } catch { throw invalid(); }
  if (input.length > 8192 || url.protocol !== 'folio:' || !url.hostname || url.username || url.password || url.search) throw invalid();
  const space = /^\/s\/([a-z2-7]{26})$/.exec(url.pathname)?.[1];
  if (!space) throw invalid();
  const fields = new URLSearchParams(url.hash.slice(1));
  const invite: Record<string,string> = {space};
  for (const k of required) {
    const values = fields.getAll(k);
    if (values.length !== 1 || !values[0]) throw invalid();
    invite[k] = values[0];
  }
  for (const k of routes) if (fields.has(k)) invite[k] = fields.get(k)!;
  const version = fields.get('appVersion');
  if (version && /^\d{1,6}\.\d{1,6}\.\d{1,6}(?:-[a-zA-Z0-9.-]{1,48})?$/.test(version)) invite.appVersion=version;
  return invite;
}

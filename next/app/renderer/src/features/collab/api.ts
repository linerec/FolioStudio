import { tr } from '../../i18n';

export async function engine<T>(cmd: string, fields: Record<string, unknown> = {}, key = 'result'): Promise<T> {
  const { header } = await window.folio.request({ ...fields, cmd });
  if (!header.ok) throw new Error(header.error || tr('요청을 완료할 수 없습니다.'));
  return header[key] as T;
}
export const query = <T,>(command: string, fields?: Record<string, unknown>) => engine<T>('collab.' + command, fields);

export interface Assignment {
  person: string; document: string; pages: string[]; reference_pages: string[];
  phase: 'Ready' | 'Editing' | 'Submitted' | 'Locked' | 'Complete' | 'Revoked';
  permission: 'Text' | 'TextImages' | 'Layout'; deadline: number | null; edited_since_submission: boolean;
  /** Stories this assignment edits as part of a thread kept with the rest (16-23). Disjoint ranges include their paragraph numbers. */
  keptThreads?: KeptThread[];
}
export type KeptThread = {story:string; frames:string[]; overflow:number; start?:number; end?:number; sections?:{start:number;end:number}[]; before?:boolean; after?:boolean};
/** Why the thread cannot be kept (codes of `collab.assignmentPreview` `keepReason`). */
export function keepReasonText(code:string) {
  return code==='keptThreadSplit' ? tr('할당하지 않은 페이지를 사이에 두고 이어지는 텍스트는 연결을 유지한 채 할당할 수 없습니다.')
    : code==='unsupportedStory' ? tr('이 텍스트에는 문단 단위로 나눌 수 없는 내용이 있어 연결을 유지한 채 할당할 수 없습니다.')
    : code==='keptThreadOverlap' ? tr('이 텍스트의 같은 문단이 이미 다른 할당에 있습니다.')
    : tr('문서의 할당 범위와 텍스트 연결을 다시 확인하십시오.');
}
export function keptLabel(k:KeptThread) {
  if (k.sections && k.sections.length > 1) {
    const ranges = k.sections.map(({start,end}) => `${start+1}–${Math.max(start+1,end)}`).join(', ');
    return tr('글 흐름 일부(문단 {0})',{0:ranges});
  }
  return k.start===undefined || k.end===undefined ? tr('글 흐름 일부') : tr('글 흐름 일부(문단 {0}–{1})',{0:k.start+1,1:Math.max(k.start+1,k.end)});
}
export type Member = { name: string; color: string };
export type Device = { person: string; name: string; os: string; allowed: boolean };
export type Status = {
  accessRemoved?:boolean; withdrawn?:Record<string,{pages:string[];objects:string[]}>;
  pendingByPerson?: Record<string, {pending:number; unknownDevices:number}>;
  blockedDevices?:string[]; openDocuments?: string[]; loginLocks?: string[]; hostChanged?: string; space?: string; revision?:number; region: string; address?: string; members?: Record<string, Member>; devices?: Record<string, Device>;
  assignments?: Record<string, Assignment>; connected?: boolean; closed?: boolean; projectRestored?: boolean;
  objectPages?:Record<string,Record<string,string[]>>;
  keptThreads?:Record<string,KeptThread[]>;
  historyHeads?:Record<string,[number,string]>;
  historyScopes?:Record<string,string>;
  ownership?: Record<string,Record<string,string>>; color?:string; conflictCount?:number; relayConnected?:boolean;
  outgoing?: {pending: number; needsAttention?: number; deposited?: number; expiresAt?: number|null}; route?: string; locks?: ({ Assignment: string } | { Page: { document: string; page: string } } | { Object: { document: string; id: string } })[];
};
export type Presence = {device: string; person: string; host: boolean; own?:boolean; name?:string; color?:string; following: boolean; position: {
  document: string; page: string; object?: string; cursor?: number; drag?: number[]; viewport?:import('./viewport').SharedView;
}};
export type Conflict = {document: string; object: string; kind: string; choices?: string[]; held?: string};
export type Preview = {
  object:string; basePage?:{png:string}; hostPage?:{png:string}; incomingPage?:{png:string};
  base:string; host:string|null; incoming:string;
  comparison?:{base:string;left:string;right:string;words:import('./CompareView').WordEdit[];changes:import('./CompareView').ComparisonChange[]};
};
export type Submission = {assignment: string; number: number; time: number; version: string; warnings: string[]};
export type Region = {id: string; country: string; nameKo: string; nameEn: string; servers: {
  id: string; notice?: string; endpoint?: unknown; status?: {availability: string; measurement?: {medianMs: number; status: {state:string;loadPercent:number;notice?:string}}}
}[]};
export type Page = {id: string; name: string; index: number};
export function phaseLabel(a: Assignment) {
  if (a.edited_since_submission) return tr('제출 후 수정됨');
  return { Ready: tr('시작 전'), Editing: tr('진행 중'), Submitted: tr('제출됨'), Locked: tr('승인됨(잠김)'), Complete: tr('할당 완료'), Revoked: tr('할당 해제') }[a.phase];
}
export function permissionLabel(p: Assignment['permission']) {
  return { Text: tr('텍스트 편집'), TextImages: tr('텍스트 및 이미지 편집'), Layout: tr('페이지 레이아웃 편집') }[p];
}

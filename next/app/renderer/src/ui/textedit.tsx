import { typedAutoCorrect } from '../features/spelling/typing';
import { t as tr } from '../i18n';
// One serialized input stream per document. DOM/IME offsets never reach the engine:
// its indexes are Unicode scalars; arrows and deletion advance whole graphemes.
import { useContext, useEffect, useRef, useState } from 'react';
import { commandKey, textKey, verticalMove, type TextKey } from './keys';
import { paragraphRangeAt, scalarCount, textBoundary, wordRangeAt } from './text-boundaries';
import { clipboardSpacingCaretDelta } from './text-clipboard-spacing';
import { droppedTextStart, textDropEdit } from './text-drop';
import { insertedNoteCursor, noteInsertion, noteTarget, type NoteKind } from './text-notes';
import type { TableActions, TableSelection } from './table-selection';
import { useTableEditor } from './useTableEditor';
import { PreviewEditContext, type PreviewPort } from './controls/usePreviewEdit';
import { type EditCommand, type EditResult, type TextGeometry, type TextHit, type TextFragment, type TextFormat, type TextProperties, type TextRect, textCursor, textHit, textSelection, textStory, textFormat, textCopy, textNavigate } from '../engine';

type SingleCharacterCommand = Extract<EditCommand, { op: 'insertSpecial' | 'insertGlyph' | 'insertVariable' }>;
type ReplaceOptions = {
  source?: 'typing' | 'clipboard' | 'composition';
  deletion?: Extract<TextKey, { action: 'delete' }>;
  fragment?: TextFragment;
  props?: TextProperties;
};

export type TextSelectionState = { story:string;start:number;end:number;format:TextFormat;fonts:Record<string,string[]>; features:string[]; nested?:boolean;
  noteContext?: import('../engine').NoteContext;
  /** Text variable instances (and page number marks) in the selection: Convert Variable to Text needs one. */
  variables:number };
export type { TableActions, TableSelection } from './table-selection';
export type TextActions = { history: (redo: boolean) => void; exit: () => Promise<void>;
  footnote: () => void;
  /** Type ▸ Insert Endnote: the reference goes after the selection (a range keeps its text). */
  endnote: () => void;
  goToFootnote: () => void;
  goToEndnote: () => void;
  format: (props:TextProperties)=>Promise<void>;
  /**
   * The engine's preview session for the character and paragraph panels' number fields (ui/controls/README.ko.md): a value tried is shown
   * provisionally, and made one undo step or given back exactly. Unlike `format` it leaves the keyboard focus in the field.
   */
  preview: PreviewPort | null;
  style:(kind:'paragraph'|'character',style:string,clear:boolean)=>void;
  clearOverrides:()=>void;
  insertGlyph:(text:string,props:TextProperties)=>void;
  /** Glyphs panel: one glyph of a face by glyph id (engine command `insertGlyph`; a glyph without a Unicode value too). */
  insertGlyphById:(family:string,style:string,glyph:number)=>void;
  /** Type ▸ Bulleted & Numbered Lists: bullets (numbers false) or numbers on / off for the selection's paragraphs. */
  list:(numbers:boolean)=>void;
  /** Type ▸ Bulleted & Numbered Lists ▸ Restart/Continue Numbering. */
  restartNumbering:()=>void;
  clipboard:(how:'copy'|'cut'|'paste'|'pastePlain')=>void; selectAll:()=>void; clear:()=>void;
  /** Type ▸ Insert Special Character / White Space / Break Character, in place of the selection. */
  special:(name:string)=>void;
  /** Type ▸ Text Variables ▸ Insert Variable: an instance of the text variable (its `Self`), in place of the selection. */
  variable:(id:string)=>void;
  /** Type ▸ Text Variables ▸ Convert Variable to Text: the instances in the selection become the text they show. */
  convertVariables:()=>void;
  /** Type ▸ Change Case of the selection. */
  changeCase:(mode:'UPPERCASE'|'LOWERCASE'|'TITLECASE'|'SENTENCECASE')=>void };
type Session = TextHit & { anchor: number; text: string; affinity: string; nested?:boolean; noteContext?: import('../engine').NoteContext };
type CursorState = Pick<Session, 'story' | 'at' | 'anchor' | 'affinity'>;
const cursorState = (s: Session): CursorState => ({ story: s.story, at: s.at, anchor: s.anchor, affinity: s.affinity });

async function selectCurrentLine(session: Session) {
  const { caret } = await textSelection(session.story, session.at, session.at);
  if (!caret) return;
  session.anchor = caret.lineStart;
  session.at = caret.lineSelectionEnd;
  session.affinity = 'upstream';
}

type Options = {
  reveal?: {story:string;start:number;end:number;allowOverset?:boolean}|null;
  editable: boolean; tool: string; document: string; revision: unknown;
  tripleClickSelectsLine?: boolean;
  /** Preferences ▸ Type ▸ Adjust Spacing Automatically When Cutting and Pasting Words (on unless false): a cut or paste runs the engine's adjustSpacing too. */
  smartSpacing?: boolean;
  /** Preferences ▸ Type ▸ Drag and Drop Text Editing ▸ Enable in Layout View (off unless true): selected text dragged moves (Ctrl or Alt: a copy). */
  dragDrop?: boolean;
  edit: (label: string, commands: EditCommand[]) => Promise<EditResult | null>;
  history: (redo: boolean) => Promise<EditResult | null>;
  actions: React.MutableRefObject<TextActions | null>;
  onState: (state:TextSelectionState|null)=>void;
  onTable?: (state: TableSelection | null) => void;
  /** Filled while cells are selected: select others of the same table, leave the cells. */
  tableActions?: React.MutableRefObject<TableActions | null>;
  onTableKey?: (event: KeyboardEvent) => boolean;
  selectFrame: (frame: string, page: number) => void;
  enterTool: () => void; exitTool: () => void; note: (message: string) => void;
};
// A fragment stays inside its source document. Only our own clipboard token restores
// formatting; external/system text is always inserted as plain text.
let clipboard: {token:string;document:string;fragment:TextFragment}|null=null;
// Edit ▸ Paste without Formatting: the next paste drops the copied formatting, so the text takes
// the formatting where it lands (as typing does).
let plainPaste=false;

export function useTextEditor(options: Options) {
  const opts = useRef(options); opts.current = options;
  const session = useRef<Session | null>(null);
  const [state, setState] = useState<Session | null>(null);
  const [geometry, setGeometry] = useState<TextGeometry>({ caret: null, rects: [] });
  const [preedit, setPreedit] = useState('');
  const [compositionCaret, setCompositionCaret] = useState<TextGeometry['caret']>(null);
  const textarea = useRef<HTMLTextAreaElement>(null);
  const composing = useRef(false);
  const suppressCommit = useRef<string | null>(null);
  const chain = useRef(Promise.resolve());
  const queueEpoch = useRef(0);
  const formatBatch = useRef<{session:Session; document:string; from:Element|null; pending:Promise<EditResult|null>[]; done:Promise<void>}|null>(null);
  const alive = useRef(true);
  const knownRev = useRef<number | null>(null);
  // how many characters of the word before the caret were typed (the engine counts; autocorrect leaves a word nobody typed alone)
  const typedRun = useRef(0);
  // Only cursor positions belong here. The engine owns byte-splice undo; retaining a
  // whole story per keypress would turn a long article's history into quadratic storage.
  const selectionHistory = useRef<{ before: CursorState; after: CursorState }[]>([]);
  const undone = useRef<typeof selectionHistory.current>([]);
  const dragging = useRef(false);
  /** Drag and drop text editing (tools-c2): the range picked up, where the pointer went down and where it is now; `dropCaret` is drawn where it would land. */
  const textDrag = useRef<{ story: string; lo: number; hi: number; from: [number, number, number, string | undefined]; to?: [number, number, number, string | undefined] } | null>(null);
  const [dropCaret, setDropCaret] = useState<TextRect | null>(null);
  const desiredX=useRef<number|undefined>(undefined);
  const formats=useRef<{format:TextFormat;fonts:Record<string,string[]>;features:string[]}>({format:{},fonts:{},features:[]});
  const copied=useRef<{key:string;fragment:TextFragment}|null>(null);
  const publish = () => {
    const s=session.current; setState(s ? { ...s } : null);
    opts.current.onState(s ? {story:s.story,nested:s.nested,noteContext:s.noteContext,start:Math.min(s.at,s.anchor),end:Math.max(s.at,s.anchor),variables:Array.from(s.text).slice(Math.min(s.at,s.anchor),Math.max(s.at,s.anchor)).filter(c=>c==='\u0018').length,...formats.current}:null);
  };
  const enqueue = (work: () => Promise<void>) => {
    // A cursor/content operation is a barrier: subsequent formatting must wait for it.
    formatBatch.current = null;
    queueEpoch.current++;
    const document = opts.current.document;
    chain.current = chain.current.then(() => { if (alive.current && opts.current.document === document) return work(); }).catch((e) => opts.current.note(String(e.message ?? e)));
    return chain.current;
  };
  const focus = () => textarea.current?.focus({ preventScroll: true });
  const restoreFocus = (from: Element | null) => {
    const now = document.activeElement;
    if (!now || now === document.body || now === from || now === textarea.current) focus();
  };
  const refresh = async () => {
    const s = session.current;
    if (!s) return;
    let info: Awaited<ReturnType<typeof textStory>>;
    try { info = await textStory(s.story, s.at); } catch (e) {
      // the cell with the cursor is gone (merged, deleted): its place in the table is selected
      const c = cells.current;
      if (c?.cursor !== s.story) throw e;
      clearText();
      await selectCells({ ...c, cursor: undefined });
      return;
    }
    if (knownRev.current !== null && knownRev.current !== info.rev) {
      selectionHistory.current = []; undone.current = [];
    }
    knownRev.current = info.rev;
    s.nested = info.cell;
    s.noteContext = info.noteContext;
    s.text = info.text; s.at = Math.min(s.at, info.length); s.anchor = Math.min(s.anchor, info.length);
    const g = await textSelection(s.story, s.anchor, s.at, s.affinity);
    formats.current=await textFormat(s.story,Math.min(s.at,s.anchor),Math.max(s.at,s.anchor));
    copied.current=null;
    if(s.at!==s.anchor) {
      try { const r=await textCopy(s.story,Math.min(s.at,s.anchor),Math.max(s.at,s.anchor)); copied.current={key:`${s.story}:${s.anchor}:${s.at}:${info.rev}`,fragment:r.fragment}; }
      catch { /* Inline objects deliberately cannot enter the plain-text clipboard. */ }
    }
    if (!alive.current || session.current !== s) return;
    if (g.caret) { s.frame=g.caret.frame; s.page=g.caret.page; }
    setGeometry(g); publish();
    if (info.overset && !g.caret) opts.current.note(tr("넘친 글을 편집하고 있습니다."));
  };
  const selectWholeStory = (source: 'menu' | 'keyboard') => enqueue(async () => {
    const s = session.current;
    if (!s) return;
    s.anchor = 0;
    s.at = scalarCount(s.text);
    await textCursor(s.story);
    await refresh();
    if (source === 'menu') focus();
  });
  const recordSelectionEdit = (before: CursorState, current: Session) => {
    selectionHistory.current.push({ before, after: cursorState(current) });
    undone.current = [];
  };
  const history = (redo: boolean) => {
    const focusFrom = document.activeElement;
    enqueue(async () => {
      // Undo/Redo of the document does not need a caret: the session can have ended (a note placed with the Note tool leaves
      // the text) while the menu still offers the command until React has rendered the new state; the command was dropped then.
      const s = session.current;
      if (composing.current) return;
      const r = await opts.current.history(redo);
      if (!r) return;
      knownRev.current = r.rev;
      if (!s) return;
      const from = redo ? undone.current : selectionHistory.current;
      const to = redo ? selectionHistory.current : undone.current;
      const h = from.pop();
      if (h && (redo ? h.before.story : h.after.story) === s.story) {
        const saved = redo ? h.after : h.before;
        s.story = saved.story;
        s.at = saved.at; s.anchor = saved.anchor; s.affinity = saved.affinity;
      }
      if (h) to.push(h);
      await refresh(); restoreFocus(focusFrom);
    });
  };
  const clearText = () => {
    session.current = null;
    setGeometry({ caret: null, rects: [] });
    publish();
  };
  const exit = () => { enqueue(async () => {
    const c = cells.current, s = session.current;
    if (!c && !s) return;
    if (c) clearCells();
    composing.current = false; setPreedit(''); clearText();
    textarea.current?.blur();
    const at = (c ?? s)!;
    opts.current.selectFrame(at.frame, at.page); opts.current.exitTool();
  }); return chain.current; };
  // The preview port of the number fields: the window's session, with what the text editor keeps next to the engine's revision
  // (the cursor of each undo step) looked after when a trial ends. A trial changes no text, so the cursor stays where it is.
  const previewSession=useContext(PreviewEditContext);
  const noteRev=(r:unknown)=>{const rev=(r as {rev?:number}|null)?.rev;if(typeof rev==='number')knownRev.current=rev;};
  const settlePreview=(commit:boolean)=>new Promise<unknown>(resolve=>enqueue(async()=>{
    const s=session.current,before=s?cursorState(s):null,rev=knownRev.current;
    let r:EditResult|null=null;
    try{r=(commit?await previewSession!.commit():await previewSession!.cancel()) as EditResult|null;}finally{resolve(r);}
    if(!r)return;
    knownRev.current=r.rev;await refresh();
    if (commit && s && before && r.rev !== rev) recordSelectionEdit(before, s);
  }));
  const previewPort:PreviewPort|null=previewSession?{
    get open(){return previewSession.open;},
    apply:(label,commands,onReply)=>{if(!composing.current)previewSession.apply(label,commands,r=>{noteRev(r);onReply?.(r);});},
    commit:()=>settlePreview(true),
    cancel:()=>settlePreview(false),
    discard:()=>previewSession.discard(),
  } as PreviewPort:null;
  const applyFormat=(make:(s:Session)=>EditCommand,label:string,pipeline=false)=>{
    // Where the keyboard focus was when the button or list was used. The text takes the focus back when the edit is shown, but not from a box the
    // user has moved on to meanwhile (a slow story: typing a size into the next field would be cut off, and the half-typed entry committed).
    const from=document.activeElement;
    const active=formatBatch.current;
    if(pipeline&&active&&alive.current&&active.document===opts.current.document&&active.session===session.current&&!composing.current){
      active.pending.push(opts.current.edit(label,[make(active.session)]));
      active.from=from;
      return active.done;
    }
    const epoch=queueEpoch.current+1;
    return enqueue(async()=>{
      const s=session.current;if(!s || composing.current) return;
      const before=cursorState(s), rev=knownRev.current;
      if(pipeline){
        // Formatting keeps the selection fixed. Send consecutive field commits in order
        // without waiting for layout and panel refresh between them.
        const batch={session:s,document:opts.current.document,from,pending:[opts.current.edit(label,[make(s)])],done:chain.current};
        if(queueEpoch.current===epoch)formatBatch.current=batch;
        try{
          for(const request of batch.pending){
            const r=await request;if(!r)continue;
            if (r.rev !== knownRev.current) recordSelectionEdit(before, s);
            knownRev.current=r.rev;
          }
        }finally{if(formatBatch.current===batch)formatBatch.current=null;}
        await refresh();restoreFocus(batch.from);
        return;
      }
      const r=await opts.current.edit(label,[make(s)]);if(!r)return;
      knownRev.current=r.rev;await refresh();
      restoreFocus(from);
      if (r.rev !== rev) recordSelectionEdit(before, s);
    });
  };
  const { cells, cellState, cellRects, selectCells, clearCells, pointCell, handleTableKey, actions: tableActions } = useTableEditor({
    enqueue, exit, focus, refresh, clearText,
    alive: () => alive.current,
    story: () => session.current?.story,
    startText: cursor => {
      session.current = { ...cursor, affinity: 'downstream' };
      desiredX.current = undefined;
    },
    edit: async (label, commands) => {
      const r = await opts.current.edit(label, commands);
      if (!r) return false;
      knownRev.current = r.rev;
      return true;
    },
    onTable: selection => opts.current.onTable?.(selection),
    onTableKey: event => opts.current.onTableKey?.(event),
  });
  if (options.tableActions) options.tableActions.current = tableActions;
  options.actions.current = state ? { history, exit,
    footnote:()=>insertNote('footnote'),
    endnote:()=>insertNote('endnote'),
    goToFootnote:()=>goToNote('footnote'),
    goToEndnote:()=>goToNote('endnote'),
    clipboard:how=>{focus();plainPaste=how==='pastePlain';void window.folio.clipboardCommand(how==='pastePlain'?'paste':how).catch(e=>{plainPaste=false;opts.current.note(String(e));});},
    selectAll: () => selectWholeStory('menu'),
    clear:()=>replace(''),
    insertGlyph: (text, props) => replace(text, { props }),
    insertGlyphById: (family, style, glyph) => insertOneCharacter((story, at) => ({
      label: tr('글리프 삽입'), command: { op: 'insertGlyph', story, at, family, style, glyph }
    })),
    special: special => insertOneCharacter((story, at) => ({
      label: tr('특수 문자 삽입'), command: { op: 'insertSpecial', story, at, special }
    })),
    variable: variable => insertOneCharacter((story, at) => ({
      label: tr('텍스트 변수 삽입'), command: { op: 'insertVariable', story, at, variable }
    })),
    convertVariables:()=>convertVariables(),
    changeCase:mode=>applyFormat(s=>({op:'changeCase',story:s.story,start:Math.min(s.at,s.anchor),end:Math.max(s.at,s.anchor),mode}),tr('대/소문자 변경')),
    preview:previewPort,
    format:props=>applyFormat(s=>({op:'textFormat',story:s.story,start:Math.min(s.at,s.anchor),end:Math.max(s.at,s.anchor),props}),tr("글 서식"),true),
    restartNumbering:()=>applyFormat(s=>({op:'toggleNumberingRestart',story:s.story,start:Math.min(s.at,s.anchor),end:Math.max(s.at,s.anchor)}),tr('번호 다시 매기기/계속 매기기')),
    list:numbers=>applyFormat(s=>({op:'toggleList',story:s.story,start:Math.min(s.at,s.anchor),end:Math.max(s.at,s.anchor),numbers}),numbers?tr('번호 적용/제거'):tr('글머리 기호 적용/제거')),
    style:(kind,style,clear)=>applyFormat(s=>({op:kind==='paragraph'?'paragraphStyle':'characterStyle',story:s.story,start:Math.min(s.at,s.anchor),end:Math.max(s.at,s.anchor),style,clear}),tr("글 스타일")),
    clearOverrides:()=>applyFormat(s=>({op:'clearTextOverrides',story:s.story,start:Math.min(s.at,s.anchor),end:Math.max(s.at,s.anchor)}),tr('모든 재정의 지우기'))
  } : null;
  useEffect(() => {
    alive.current = true;
    return () => { alive.current = false; opts.current.actions.current = null; };
  }, []);
  useEffect(() => {
    session.current = null; publish(); setGeometry({ caret: null, rects: [] }); setPreedit('');
    clearCells();
    selectionHistory.current = []; undone.current = [];
    knownRev.current = null;
  }, [options.document]);
  useEffect(() => {
    if (session.current) enqueue(refresh);
    if (cells.current) enqueue(async () => { const c = cells.current; if (c) await selectCells(c); });
  }, [options.revision]);
  useEffect(() => {
    const wanted=options.reveal;if(!wanted)return;
    enqueue(async()=>{
      if(composing.current||!opts.current.editable)return;
      const info=await textStory(wanted.story);
      const g=await textSelection(wanted.story,wanted.start,wanted.end);
      let c: {frame:string;page:number}|undefined=g.caret??g.rects[0];
      if(!c&&wanted.allowOverset){
        const first=await textSelection(wanted.story,0,0);
        c=first.caret??first.rects[0];
        if(!c){
          const {header}=await window.folio.request({cmd:'textLayout',story:wanted.story});
          if(header.ok)c=(header.frames as {frame:string;page:number}[]).at(-1);
        }
      }
      if(!c){opts.current.note(tr('찾은 글이 넘침 영역에 있습니다.'));return;}
      session.current={story:wanted.story,frame:c.frame,page:c.page,at:wanted.end,anchor:wanted.start,text:info.text,affinity:'downstream'};
      opts.current.enterTool();opts.current.selectFrame(c.frame,c.page);
      await refresh();
    });
  },[options.reveal]);
  // The Gradient tool keeps the text selection (InDesign 2025, real input: choosing it with a range or a caret selected keeps both, and keys still type);
  // any other tool ends the text editing.
  useEffect(() => { if ((session.current || cells.current) && (!options.editable || (options.tool !== 'type' && !(options.tool === 'gradient' && !cells.current)))) exit(); }, [options.editable, options.tool]);
  useEffect(() => { if (state || cellState) focus(); }, [!!state, !!cellState]);
  useEffect(() => {
    // Keep the native IME candidate window next to the page caret even though the
    // textarea's own glyphs are transparent. Zoom and scrolling use actual CSS pixels.
    const c=preedit ? compositionCaret ?? geometry.caret : geometry.caret;
    const pg=c && document.querySelector<HTMLElement>(`.page[data-page="${c.page}"]`);
    const view=pg?.closest<HTMLElement>('.view');
    const width=pg?.querySelector<SVGSVGElement>('.text-edit-overlay')?.viewBox.baseVal.width;
    if (c && pg && view && width) {
      const b=pg.getBoundingClientRect(), v=view.getBoundingClientRect(), k=b.width/width;
      const x=b.left+c.rect[0]*k, top=b.top+c.rect[1]*k, bottom=b.top+c.rect[3]*k;
      view.scrollLeft += x<v.left+16 ? x-v.left-16 : x>v.right-16 ? x-v.right+16 : 0;
      view.scrollTop += top<v.top+16 ? top-v.top-16 : bottom>v.bottom-16 ? bottom-v.bottom+16 : 0;
    }
    const position = () => {
      const c=preedit ? compositionCaret ?? geometry.caret : geometry.caret, el=textarea.current;
      const pg=c && document.querySelector<HTMLElement>(`.page[data-page="${c.page}"]`);
      if (!c || !el || !pg) return;
      const b=pg.getBoundingClientRect();
      const svg=pg.querySelector<SVGSVGElement>('.text-edit-overlay');
      const width=svg?.viewBox.baseVal.width;
      if (!width) return;
      const k=b.width/width;
      el.style.left=`${b.left+c.rect[0]*k}px`; el.style.top=`${b.top+c.rect[1]*k}px`;
      el.style.height=`${Math.max(1,(c.rect[3]-c.rect[1])*k)}px`;
    };
    position(); window.addEventListener('scroll',position,true); window.addEventListener('resize',position);
    return () => { window.removeEventListener('scroll',position,true); window.removeEventListener('resize',position); };
  }, [geometry, compositionCaret, !!preedit]);

  const point = (page: number, x: number, y: number, frame?: string, extend = false, sameStory = false, clicks = 1) => enqueue(async () => {
    if (!opts.current.editable || composing.current) return;
    const { stop, cell } = await pointCell(page, x, y, extend, sameStory);
    if (stop) return;
    const { hit } = await textHit(page, x, y, frame, cell?.id);
    if (!hit) {
      if (cell && !sameStory) { clearText(); focus(); }
      return;
    }
    const old = session.current;
    if (sameStory && old?.story !== hit.story) return;
    const info = await textStory(hit.story);
    await textCursor(hit.story);
    // Snap a hit inside a multi-scalar grapheme to its leading boundary.
    const at = textBoundary(info.text, hit.at + 1, 'character', -1);
    session.current = { ...hit, at, anchor: extend && old?.story === hit.story ? old.anchor : at, text: info.text, affinity: 'downstream' };
    typedRun.current = 0; // a click puts the caret somewhere new: the word before it was not typed (arrow keys keep the count, measured)
    desiredX.current=undefined;
    const s=session.current;
    if(clicks===2) {
      const word = wordRangeAt(info.text, at);
      if(word){s.anchor=word.start;s.at=word.end;}
    } else if(clicks===3 && opts.current.tripleClickSelectsLine !== false) {
      await selectCurrentLine(s);
    } else if(clicks>=3) {
      const paragraph = paragraphRangeAt(info.text, at);
      s.anchor = paragraph.start;
      s.at = paragraph.end;
    }
    opts.current.enterTool(); opts.current.selectFrame(hit.frame, hit.page);
    await refresh(); focus();
  });
  const replace = (text: string, { source = 'typing', deletion, fragment, props }: ReplaceOptions = {}) => enqueue(async () => {
    const s = session.current;
    if (!s || !opts.current.editable) return;
    let lo = Math.min(s.at, s.anchor), hi = Math.max(s.at, s.anchor);
    if (lo === hi && deletion) {
      const { direction, unit } = deletion;
      const caret=unit==='line' ? (await textSelection(s.story,s.anchor,s.at,s.affinity)).caret : null;
      const at=unit==='line' ? (direction<0 ? caret?.lineStart??lo : caret?.lineEnd??hi)
        : textBoundary(s.text, s.at, unit, direction);
      if (direction < 0) lo = at; else hi = at;
    }
    const commands: EditCommand[] = [];
    // Typing rules (Edit ▸ Spelling ▸ Autocorrect, typographer's quotes): the engine says whether typing this text changes the word it finishes or a
    // quote (typeText does it, in one step; a corrected word and the character that finished it are two steps, as in InDesign)
    let caretAt = lo + scalarCount(text);
    const typing = source === 'typing' && lo === hi && !deletion && !fragment && !props && !!text;
    const rule = typing && typedAutoCorrect.current ? await typedAutoCorrect.current(s.story, lo, text, typedRun.current).catch(() => null) : null;
    if (typing) typedRun.current = rule ? rule.run : 0;
    else if (lo === hi && deletion?.direction === -1) typedRun.current = Math.max(0, typedRun.current - 1);
    else typedRun.current = 0;
    const corrected = rule?.fix ?? null;
    let followUp: NonNullable<typeof corrected>['split'] | null = null;
    if (corrected?.split?.typedFirst) {
      // Enter: the paragraph break goes in first and the correction after it (InDesign: the first undo takes the correction back, the break stays)
      commands.push({ op: 'insertText', story: s.story, at: lo, text });
      caretAt = lo + scalarCount(text);
      followUp = corrected.split;
    } else if (corrected?.split) {
      // the correction is its own undo step; the typed character goes in as the next one (through the common path below)
      const sp = corrected.split, first = cursorState(s), wordEnd = sp.start + scalarCount(sp.word);
      const fixed = await opts.current.edit(tr('자동 고침'), [{ op: 'deleteText', story: s.story, start: sp.start, end: sp.end }, { op: 'insertText', story: s.story, at: sp.start, text: sp.word }]);
      if (!fixed) return;
      knownRev.current = fixed.rev;
      s.at = s.anchor = wordEnd; s.affinity = 'downstream';
      selectionHistory.current.push({ before: first, after: cursorState(s) });
      commands.push({ op: 'insertText', story: s.story, at: wordEnd, text: sp.typed });
      caretAt = corrected.caretAt;
    } else if (corrected) {
      commands.push(corrected.command);
      caretAt = corrected.caretAt;
    } else {
      if (lo !== hi) commands.push({ op: 'deleteText', story: s.story, start: lo, end: hi });
      if (text) commands.push(fragment ? {op:'pasteText',story:s.story,at:lo,fragment} : { op: 'insertText', story: s.story, at: lo, text });
      if (source === 'clipboard' && opts.current.smartSpacing !== false && (text || lo !== hi)) {
        commands.push({ op: 'adjustSpacing', story: s.story, start: lo, end: lo + scalarCount(text) });
        caretAt += clipboardSpacingCaretDelta(s.text, lo, hi, text);
      }
    }
    if (text && props) commands.push({op:'textFormat',story:s.story,start:lo,end:lo+scalarCount(text),props});
    if (!commands.length) return;
    const before = cursorState(s);
    const r = await opts.current.edit(text ? tr("글 입력") : tr("글 삭제"), commands);
    if (!r) return;
    knownRev.current = r.rev;
    desiredX.current=undefined;
    s.at = s.anchor = caretAt; s.affinity = 'downstream';
    if (followUp) {
      const sp = followUp, mid = cursorState(s);
      const fixed = await opts.current.edit(tr('자동 고침'), [{ op: 'deleteText', story: s.story, start: sp.start, end: sp.end }, { op: 'insertText', story: s.story, at: sp.start, text: sp.word }]);
      if (fixed) { knownRev.current = fixed.rev; s.at = s.anchor = corrected!.caretAt; selectionHistory.current.push({ before, after: mid }, { before: mid, after: cursorState(s) }); undone.current = []; }
      await refresh();
      return;
    }
    await refresh();
    selectionHistory.current.push({ before, after: cursorState(s) }); undone.current = [];
  });
  const insertOneCharacter = (
    makeInsertion: (story: string, at: number) => { label: string; command: SingleCharacterCommand }
  ) => enqueue(async () => {
    const s = session.current;
    if (!s || !opts.current.editable) return;
    const lo = Math.min(s.at, s.anchor), hi = Math.max(s.at, s.anchor);
    const commands: EditCommand[] = [];
    if (lo !== hi) commands.push({ op: 'deleteText', story: s.story, start: lo, end: hi });
    const { label, command } = makeInsertion(s.story, lo);
    commands.push(command);
    const before = cursorState(s);
    const r = await opts.current.edit(label, commands);
    if (!r) return;
    knownRev.current = r.rev;
    desiredX.current = undefined;
    s.at = s.anchor = lo + 1; s.affinity = 'downstream';
    await refresh(); focus();
    recordSelectionEdit(before, s);
  });
  // Type ▸ Text Variables ▸ Convert Variable to Text: the instances in the selection become the text they show; the cursor stays where the
  // selection began.
  const convertVariables = () => enqueue(async () => {
    const s = session.current;
    if (!s || !opts.current.editable) return;
    const lo = Math.min(s.at, s.anchor), hi = Math.max(s.at, s.anchor);
    const before = cursorState(s);
    const r = await opts.current.edit(tr('변수를 텍스트로 변환'), [{ op: 'convertVariableToText', story: s.story, start: lo, end: hi }]);
    if (!r) return;
    knownRev.current = r.rev;
    desiredX.current = undefined;
    s.at = s.anchor = lo; s.affinity = 'downstream';
    await refresh(); focus();
    recordSelectionEdit(before, s);
  });
  const placeNoteCursor = async (s: Session, story: string, at: number) => {
    s.story = story;
    s.at = s.anchor = at;
    s.affinity = 'downstream';
    desiredX.current = undefined;
    await textCursor(story);
    await refresh();
    focus();
  };
  const insertNote = (kind: NoteKind) => enqueue(async () => {
    const s = session.current;
    if (!s) return;
    const command = noteInsertion(kind, s, composing.current);
    if (!command) return;
    const before = cursorState(s);
    const label = kind === 'footnote' ? tr('각주 삽입') : tr('미주 삽입');
    const r = await opts.current.edit(label, [command]);
    if (!r) return;
    const target = insertedNoteCursor(command, r);
    if (!target) return;
    knownRev.current = r.rev;
    const at = target.at === 'end' ? (await textStory(target.story)).length : target.at;
    await placeNoteCursor(s, target.story, at);
    recordSelectionEdit(before, s);
  });
  const goToNote = (kind: NoteKind) => enqueue(async () => {
    const s = session.current;
    if (!s || s.at !== s.anchor || composing.current) return;
    const target = noteTarget(kind, (await textStory(s.story, s.at)).noteContext);
    if (target) await placeNoteCursor(s, target.story, target.at);
  });
  const keyDown = (e: React.KeyboardEvent<HTMLTextAreaElement>) => {
    if (composing.current || e.nativeEvent.isComposing || e.keyCode === 229) { e.stopPropagation(); return; }
    if (handleTableKey(e)) return;
    const intent=textKey(e);
    // Ctrl/⌘ chords the story does not use (save, close, export, zoom…) go on to the commands
    // (and the function keys: Find/Change's Shift+F1..F3, the context menu's Shift+F10; tools-c1)
    if (!intent) { if (!commandKey(e) && !e.altKey && !/^F([1-9]|1[0-2])$/.test(e.code)) e.stopPropagation(); return; }
    e.stopPropagation();
    e.preventDefault();
    if (intent.action==='history') { history(intent.redo); return; }
    if (intent.action==='selectAll') { selectWholeStory('keyboard'); return; }
    if (intent.action==='selectLine') {
      enqueue(async () => {
        const s=session.current; if (!s) return;
        await selectCurrentLine(s);
        desiredX.current=undefined;
        await textCursor(s.story); await refresh();
      });
      return;
    }
    if (intent.action==='exit') { exit(); return; }
    if (intent.action === 'delete') { replace('', { deletion: intent }); return; }
    if (intent.action==='insert') { replace(intent.text); return; }
    if (intent.action==='move') {
      enqueue(async () => {
        const s = session.current; if (!s) return;
        const g = await textSelection(s.story, s.anchor, s.at, s.affinity);
        const { unit, direction:dir, extend:shiftKey } = g.vertical ? verticalMove(intent.move) : intent.move;
        if (unit==='line' || unit==='story') {
          s.at = unit==='story' ? (dir<0 ? 0 : scalarCount(s.text)) : (dir<0 ? g.caret?.lineStart ?? 0 : g.caret?.lineEnd ?? scalarCount(s.text));
          s.affinity = dir>0 ? 'upstream' : 'downstream';
        } else if (unit==='paragraph') {
          s.at = textBoundary(s.text, s.at, unit, dir);
          s.affinity='downstream';
        } else if (unit==='vertical') {
          const n=await textNavigate(s.story,s.at,dir<0?'up':'down',s.affinity,desiredX.current);
          s.at=n.at;s.affinity=n.affinity;desiredX.current=n.x;
        } else {
          const next = textBoundary(s.text, s.at, unit, dir);
          s.at = !shiftKey && s.at !== s.anchor ? (dir < 0 ? Math.min(s.at,s.anchor) : Math.max(s.at,s.anchor)) : next;
          s.affinity = 'downstream';
        }
        if(unit!=='vertical') desiredX.current=undefined;
        if (!shiftKey) s.anchor = s.at;
        await textCursor(s.story);
        await refresh();
      });
    }
  };
  const copy=(e:React.ClipboardEvent<HTMLTextAreaElement>,cut:boolean)=>{
    e.preventDefault();const s=session.current,cp=copied.current;
    if(!s || composing.current || s.at===s.anchor) return;
    if(!cp || cp.key!==`${s.story}:${s.anchor}:${s.at}:${knownRev.current}`){opts.current.note(tr("표·고정 개체를 제외한 일반 글을 선택하세요."));return;}
    const token=crypto.randomUUID();clipboard={token,document:opts.current.document,fragment:cp.fragment};
    e.clipboardData.setData('text/plain',cp.fragment.text.replace(/\r/g,'\n'));
    e.clipboardData.setData('application/x-folio-text',token);
    if (cut) replace('', { source: 'clipboard' });
  };
  const input = (
    <textarea ref={textarea} aria-label={tr("기사 글 입력")} data-text-editor="true"
      data-story={state?.story} data-text-at={state?.at} data-text-anchor={state?.anchor}
      data-table={cellState?.table} data-cells={cellState ? `${cellState.from.join(':')}-${cellState.to.join(':')}` : undefined}
      autoCapitalize="off" autoCorrect="off" spellCheck={false}
      style={{ position: 'fixed', left: -2, top: 0, width: 1, height: 1, opacity: 0, padding: 0, border: 0, resize: 'none', pointerEvents: 'none' }}
      onKeyDown={keyDown} onKeyUp={(e) => e.stopPropagation()}
      onCompositionStart={() => {
        composing.current = true; suppressCommit.current = null; setPreedit(''); setCompositionCaret(null);
        enqueue(async () => {
          const s=session.current; if (!s) return;
          const at=Math.min(s.anchor,s.at);
          const g=await textSelection(s.story,at,at);
          if (composing.current) setCompositionCaret(g.caret);
        });
      }}
      onCompositionUpdate={(e) => setPreedit(e.data)}
      onCompositionEnd={(e) => {
        composing.current = false; setPreedit(''); setCompositionCaret(null);
        suppressCommit.current = e.data; e.currentTarget.value = '';
        if (e.data) replace(e.data, { source: 'composition' });
        const committed=e.data;
        window.setTimeout(() => { if (suppressCommit.current===committed) suppressCommit.current=null; },0);
      }}
      onInput={(e) => {
        const native = e.nativeEvent as InputEvent;
        if (composing.current || native.isComposing) { setPreedit(native.data ?? e.currentTarget.value); return; }
        const value = e.currentTarget.value || native.data || '';
        e.currentTarget.value = '';
        if (suppressCommit.current !== null) {
          const duplicate = value === suppressCommit.current;
          suppressCommit.current = null; if (duplicate) return;
        }
        if (value) replace(value.replace(/\r\n|\n/g, '\r'));
      }}
      onCopy={e=>copy(e,false)} onCut={e=>copy(e,true)}
      onPaste={(e) => {
        e.preventDefault();if(composing.current)return;
        const c=clipboard,token=e.clipboardData.getData('application/x-folio-text');
        const internal=c && c.token===token && c.document===opts.current.document;
        const plain=plainPaste;plainPaste=false;
        const text = internal ? c.fragment.text : e.clipboardData.getData('text/plain').replace(/\r\n|\n/g, '\r');
        replace(text, { source: 'clipboard', fragment: internal && !plain ? c.fragment : undefined });
      }}
    />
  );
  const overlay = (page: number, width: number, height: number) => (state || cellState) && (
    <svg className="text-edit-overlay" viewBox={`0 0 ${width} ${height}`} style={{ position: 'absolute', inset: 0, width: '100%', height: '100%', pointerEvents: 'none', overflow: 'visible' }}>
      <style>{'@keyframes folioCaret { 0%,49% {opacity:1} 50%,100% {opacity:0} }'}</style>
      {geometry.rects.filter((r) => r.page === page).map((r,i) => <polygon key={i} points={r.quad.map((p) => p.join(',')).join(' ')} fill="rgba(40,120,235,.3)" />)}
      {cellRects.filter((r) => r.page === page).map((r, i) => <polygon key={`cell${i}`} data-table-cells="true" points={r.quad.map((p) => p.join(',')).join(' ')} fill="rgba(40,120,235,.3)" />)}
      {dropCaret?.page === page && <line data-text-drop="true" x1={dropCaret.quad[0][0]} y1={dropCaret.quad[0][1]} x2={dropCaret.quad[3][0]} y2={dropCaret.quad[3][1]} stroke="#1266d6" strokeWidth={2} strokeDasharray="2 2" vectorEffect="non-scaling-stroke" />}
      {state && (preedit ? compositionCaret ?? geometry.caret : geometry.caret)?.page === page && (() => {
        const c=(preedit ? compositionCaret ?? geometry.caret : geometry.caret)!, q=c.quad, b=c.rect;
        return <g>
          {state.anchor === state.at && !preedit && <line key={`${state.at}-${state.text}`} data-text-caret="true" x1={q[0][0]} y1={q[0][1]} x2={q[3][0]} y2={q[3][1]} stroke="#111" strokeWidth={1} vectorEffect="non-scaling-stroke" style={{ animation: 'folioCaret 1s step-end infinite' }} />}
          {preedit && <foreignObject x={b[0]} y={b[1]} width={Math.max(100, preedit.length * (b[3]-b[1]))} height={(b[3]-b[1])*1.5}>
            <span data-ime-preedit="true" style={{ fontFamily: '"Malgun Gothic", sans-serif', fontSize: Math.max(8,b[3]-b[1]), lineHeight: 1, background: 'white', color: '#111', borderBottom: '1px solid #1266d6' }}>{preedit}</span>
          </foreignObject>}
        </g>;
      })()}
    </svg>
  );
  // Drag and drop text editing (tools-c2): a press inside the selected text picks it up; let go elsewhere, one edit moves it there (Ctrl or Alt:
  // a copy; the engine's deleteText and pasteText, so one Undo). A press that does not move puts the cursor there, as a click does.
  const beginDrag = (page: number, x: number, y: number, frame: string, extend: boolean, clicks: number) => {
    const s = session.current;
    dragging.current = clicks === 1;
    if (!(opts.current.dragDrop && clicks === 1 && !extend && s && s.at !== s.anchor && opts.current.editable)) { textDrag.current = null; point(page, x, y, frame, extend, false, clicks); return; }
    const story = s.story, lo = Math.min(s.at, s.anchor), hi = Math.max(s.at, s.anchor);
    enqueue(async () => {
      const { hit } = await textHit(page, x, y, frame);
      if (hit && hit.story === story && hit.at >= lo && hit.at < hi) { textDrag.current = { story, lo, hi, from: [page, x, y, frame] }; return; }
      textDrag.current = null;
      point(page, x, y, frame, extend, false, clicks);
    });
  };
  const moveDrag = (page: number, x: number, y: number, frame?: string) => {
    const d = textDrag.current;
    if (!d) { point(page, x, y, frame, true, true); return; }
    d.to = [page, x, y, frame];
    enqueue(async () => {
      const { hit } = await textHit(page, x, y, frame);
      setDropCaret(hit ? (await textSelection(hit.story, hit.at, hit.at)).caret : null);
    });
  };
  const endDrag = (how?: { copy: boolean }) => {
    dragging.current = false;
    const d = textDrag.current;
    textDrag.current = null;
    if (!d) return;
    setDropCaret(null);
    if (!how) return;
    if (!d.to) { const [pg, x, y, f] = d.from; point(pg, x, y, f); return; }
    const [pg, x, y, f] = d.to;
    enqueue(async () => {
      const { hit } = await textHit(pg, x, y, f);
      if (!hit || (hit.story === d.story && hit.at >= d.lo && hit.at <= d.hi)) return;
      const { fragment } = await textCopy(d.story, d.lo, d.hi);
      const { commands, expectedStart } = textDropEdit(d, hit, fragment, {
        copy: how.copy, smartSpacing: opts.current.smartSpacing !== false,
      });
      const before = session.current ? cursorState(session.current) : null;
      const r = await opts.current.edit(how.copy ? tr('글 끌어 놓기(복사)') : tr('글 끌어 놓기'), commands);
      if (!r) return;
      knownRev.current = r.rev;
      const info = await textStory(hit.story);
      const start = droppedTextStart(info.text, fragment.text, expectedStart);
      session.current = { ...hit, at: start + (d.hi - d.lo), anchor: start, text: info.text, affinity: 'downstream' };
      opts.current.selectFrame(hit.frame, hit.page);
      await refresh(); focus();
      if (before) recordSelectionEdit(before, session.current);
    });
  };
  return { active: !!state || !!cellState, point, input, overlay, dragging,
    begin: beginDrag,
    move: moveDrag,
    end: endDrag, exit };
}

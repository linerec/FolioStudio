import type { AppContext } from '../context';
import type { Handlers } from '../../ui/handlers';
import { t as tr } from '../../i18n';
import { findItem, type ItemInfo } from '../../inspect';

type Destination = 'next' | 'previous' | 'first' | 'last';
type LocatedFrame = { page: number; item: ItemInfo };
const linkFor = (where: Destination) => where === 'next' || where === 'last' ? 'next' : 'previous';

export function threadNavigationCommands({
  doc, selection, store, info, setSelection, vp, textSelection, flash, setTextReveal,
}: AppContext): Handlers {
  const has = !!doc;
  const first = selection.length === 1 && !selection[0].content ? selection[0] : null;
  const frame = first && findItem(store.peek(first.page), first.id)?.item;
  const story = frame?.kind === 'textFrame' ? frame.text : null;
  const find = async (id: string) => {
    for (const pg of info?.pages ?? []) {
      const hit = findItem(await store.load(pg.index), id);
      if (hit) return { page: pg.index, item: hit.item };
    }
    return null;
  };
  const follow = async (start: LocatedFrame, where: Destination) => {
    let at = start;
    const link = linkFor(where);
    for (let guard = 0; guard < 10000; guard++) {
      const id = at.item.text?.[link];
      if (!id) break;
      const there = await find(id);
      if (!there) break;
      at = there;
      if (where === 'next' || where === 'previous') break;
    }
    return at.item.id === start.item.id ? null : at;
  };
  const go = async (where: Destination) => {
    if (!first || !frame?.text) return;
    const at = await follow({ page: first.page, item: frame }, where);
    if (!at) return;
    setSelection([{ page: at.page, id: at.item.id, content: false }]);
    vp.scrollToTarget({ page: at.page, bounds: at.item.bounds });
  };
  // tools-c2: with the text cursor in a story, the engine's text layout (textLayout) says which frame holds the cursor; the cursor goes to
  // the first character of that frame of the thread (a frame the text does not reach: the end of the text laid out)
  const caret = textSelection && !textSelection.nested ? textSelection : null;
  const goText = async (where: Destination) => {
    if (!caret) return;
    const r = await window.folio.request({ cmd: 'textLayout', story: caret.story });
    const frames = ((r.header as { frames?: { frame: string; lines: { start: number; end: number }[] }[] }).frames ?? []);
    const at = caret.end;
    const holds = (f: typeof frames[number], end: boolean) => f.lines.some((l) => l.start <= at && (end ? at <= l.end : at < l.end));
    const here = frames.find((f) => holds(f, false)) ?? [...frames].reverse().find((f) => holds(f, true)) ?? frames[frames.length - 1];
    if (!here) return;
    const start = await find(here.frame);
    const dest = start && await follow(start, where);
    if (!dest) {
      flash(linkFor(where) === 'next' ? tr('연결된 다음 프레임이 없습니다.') : tr('연결된 이전 프레임이 없습니다.'));
      return;
    }
    const target = frames.find((f) => f.frame === dest.item.id);
    const laidOut = Math.max(0, ...frames.flatMap((f) => f.lines.map((l) => l.end)));
    const first = target && target.lines.length ? Math.min(...target.lines.map((l) => l.start)) : laidOut;
    setTextReveal({ story: caret.story, start: first, end: first });
  };
  const run = (where: Destination) => {
    if (!has) return undefined;
    if (caret) return () => void goText(where);
    if (story?.[linkFor(where)]) return () => void go(where);
  };
  return {
    'object.key.nextFrameInThread': { run: run('next') },
    'object.key.previousFrameInThread': { run: run('previous') },
    'object.key.firstFrameInThread': { run: run('first') },
    'object.key.lastFrameInThread': { run: run('last') },
  };
}

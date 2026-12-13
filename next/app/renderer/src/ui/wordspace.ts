// The word space keys (tools-c1; InDesign's Text and Tables ▸ Increase / Decrease word space, Ctrl+Alt+\ and Ctrl+Alt+Backspace, with Shift five
// times): the space between the words of the selected text grows or shrinks by the document's kerning increment (Units & Increments, 1/1000 em),
// as tracking on each word space of the selection (each keeps its own value plus the step). One undo step. Without a range the keys fall through.
// Folio's choice: InDesign's own rule (kerning or tracking of the space) could not be measured; the tracking of the spaces gives the same look.
import { t as tr } from '../i18n';
import { textFormat, textStory, type EditCommand } from '../engine';
import type { Command } from './commands';

type Range = { story: string; start: number; end: number };
type Edit = (label: string, commands: EditCommand[]) => unknown;
/** Word spaces: the space, the no-break and the fixed-width spaces InDesign inserts (en, em, thin, hair, figure, punctuation, sixth, quarter, third). */
const SPACE = /[   -  　]/;
const MAX = 2000;
// Keep range queries short even when the spaces are far apart.
const FORMAT_SPAN = 64;

function* wordSpaceGroups(text: string, range: Range) {
  let at = 0;
  let count = 0;
  let group: number[] = [];
  // Engine offsets count Unicode code points, including characters before the selection.
  for (const character of text) {
    if (at >= range.end) break;
    if (at >= range.start && SPACE.test(character)) {
      if (group.length && at - group[0] >= FORMAT_SPAN) {
        yield group;
        group = [];
      }
      group.push(at);
      if (++count === MAX) break;
    }
    at++;
  }
  if (group.length) yield group;
}

async function readTracking(story: string, start: number, end: number) {
  const { format } = await textFormat(story, start, end);
  return typeof format.tracking === 'number' ? format.tracking : null;
}

export async function stepWordSpaces(range: Range, step: number, edit: Edit): Promise<number> {
  const { text } = await textStory(range.story);
  const commands: EditCommand[] = [];
  let inconclusiveGroups = 0;
  for (const group of wordSpaceGroups(text, range)) {
    let shared: number | null = null;
    // A style boundary may affect just one group. After two misses, use single-space reads.
    if (inconclusiveGroups < 2 && group.length > 1) {
      shared = await readTracking(range.story, group[0], group[group.length - 1] + 1).catch(() => null);
      inconclusiveGroups = shared === null ? inconclusiveGroups + 1 : 0;
    }
    for (const at of group) {
      const now = shared ?? await readTracking(range.story, at, at + 1) ?? 0;
      const tracking = Math.max(-1000, Math.min(10000, Math.round((now + step) * 1e4) / 1e4));
      commands.push({ op: 'textFormat', story: range.story, start: at, end: at + 1, props: { tracking } });
    }
  }
  if (commands.length) await edit(step > 0 ? tr('낱말 간격 늘리기') : tr('낱말 간격 줄이기'), commands);
  return commands.length;
}

export function wordSpaceCommands(range: Range | null, increment: number, editable: boolean, edit: Edit): Record<string, Partial<Command>> {
  const out: Record<string, Partial<Command>> = {};
  for (const [name, dir, times] of [['Up', 1, 1], ['Down', -1, 1], ['Up5', 1, 5], ['Down5', -1, 5]] as const) {
    out[`text.key.wordSpace${name}`] = { fallThrough: true, run: editable && range && range.end > range.start ? () => void stepWordSpaces(range, dir * times * increment, edit) : undefined };
  }
  return out;
}

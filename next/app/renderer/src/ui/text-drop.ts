import type { EditCommand, TextFragment, TextHit } from '../engine';
import { scalarCount } from './text-boundaries';

/** Build one edit using the source and destination offsets measured before the drop. */
export function textDropEdit(
  source: { story: string; lo: number; hi: number },
  target: Pick<TextHit, 'story' | 'at'>,
  fragment: TextFragment,
  options: { copy: boolean; smartSpacing: boolean },
) {
  const length = source.hi - source.lo;
  const paste: EditCommand[] = [{ op: 'pasteText', story: target.story, at: target.at, fragment }];
  if (options.smartSpacing) {
    paste.push({ op: 'adjustSpacing', story: target.story, start: target.at, end: target.at + length });
  }
  if (options.copy) return { commands: paste, expectedStart: target.at };

  const cut: EditCommand[] = [{ op: 'deleteText', story: source.story, start: source.lo, end: source.hi }];
  if (options.smartSpacing) {
    cut.push({ op: 'adjustSpacing', story: source.story, start: source.lo, end: source.lo });
  }
  // Edit the later position first so the earlier position keeps its original offset.
  if (target.story === source.story && target.at > source.hi) {
    return { commands: [...paste, ...cut], expectedStart: target.at - length };
  }
  return { commands: [...cut, ...paste], expectedStart: target.at };
}

/** Spacing edits can shift the pasted text. Use scalar offsets in the updated story. */
export function droppedTextStart(storyText: string, droppedText: string, expected: number): number {
  const chars = Array.from(storyText);
  const length = scalarCount(droppedText);
  const first = Math.max(0, expected - 3);
  const last = Math.min(chars.length - length, expected + 3);
  let start = expected;
  let bestDistance = Infinity;
  for (let at = first; at <= last; at++) {
    const distance = Math.abs(at - expected);
    if (distance < bestDistance && chars.slice(at, at + length).join('') === droppedText) {
      start = at;
      bestDistance = distance;
    }
  }
  return start;
}

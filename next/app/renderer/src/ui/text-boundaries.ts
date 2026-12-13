// Story positions count Unicode scalars. Intl.Segmenter reports UTF-16 offsets.
const graphemes = new Intl.Segmenter('ko', { granularity: 'grapheme' });
const words = new Intl.Segmenter('ko', { granularity: 'word' });

export function scalarCount(text: string) {
  return Array.from(text).length;
}

function* scalarRanges(text: string, segmenter: Intl.Segmenter) {
  let start = 0;
  for (const part of segmenter.segment(text)) {
    const end = start + scalarCount(part.segment);
    yield { start, end, word: part.isWordLike };
    start = end;
  }
}

type BoundaryUnit = 'character' | 'word';

/** A paragraph includes its closing CR. A trailing CR starts an empty paragraph. */
export function paragraphRangeAt(text: string, at: number) {
  let start = 0;
  let end = 0;
  for (const character of text) {
    end++;
    if (character === '\r') {
      if (end > at) break;
      start = end;
    }
  }
  return { start, end };
}

function* cursorStops(text: string, unit: BoundaryUnit) {
  if (unit === 'character') {
    yield 0;
    for (const range of scalarRanges(text, graphemes)) yield range.end;
  } else {
    for (const range of scalarRanges(text, words)) {
      if (range.word) yield range.start;
    }
  }
}

/** Moving and deleting by word both stop at the start of a word. */
export function textBoundary(text: string, at: number, unit: BoundaryUnit | 'paragraph', direction: -1 | 1) {
  if (unit === 'paragraph') {
    // At a paragraph start, moving back uses the paragraph immediately to its left.
    return direction < 0 ? paragraphRangeAt(text, at - 1).start : paragraphRangeAt(text, at).end;
  }
  let previous = 0;
  for (const stop of cursorStops(text, unit)) {
    if (direction < 0 && stop >= at) return previous;
    if (direction > 0 && stop > at) return stop;
    previous = stop;
  }
  return direction < 0 ? previous : scalarCount(text);
}

/** Double-click selects the entire segment, including spaces or punctuation. */
export function wordRangeAt(text: string, at: number) {
  for (const { start, end } of scalarRanges(text, words)) {
    if (start <= at && at < end) return { start, end };
  }
}

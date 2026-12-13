/** Change to the caret offset when adjustSpacing adds or removes a space before it.
 * start and end are scalar offsets in the story before the clipboard edit. */
export function clipboardSpacingCaretDelta(story: string, start: number, end: number, pasted: string) {
  const chars = Array.from(story);
  const before = chars[start - 1];
  if (pasted) {
    const startsWithWord = /^[\p{Alphabetic}\p{N}_]/u;
    return before && startsWithWord.test(before) && startsWithWord.test(pasted) ? 1 : 0;
  }
  const after = chars[end];
  const closesWord = after === undefined || /[.,;:!?)\]}…。、\r\n\u2029]/u.test(after);
  return (before === ' ' || before === '\u3000') && closesWord ? -1 : 0;
}

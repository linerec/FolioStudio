import type { EditCommand, EditResult, NoteContext, TextHit } from '../engine';

export type NoteKind = 'footnote' | 'endnote';
type Cursor = Pick<TextHit, 'story' | 'at'>;
type Selection = Cursor & { anchor: number; nested?: boolean };
type InsertNote = Extract<EditCommand, { op: 'insertFootnote' | 'insertEndnote' }>;

/** Footnotes need a caret. An endnote leaves a range intact and follows its upper bound. */
export function noteInsertion(kind: NoteKind, selection: Selection, composing: boolean): InsertNote | undefined {
  const { story, at, anchor, nested } = selection;
  if (nested || composing) return;
  if (kind === 'footnote') {
    if (at === anchor) return { op: 'insertFootnote', story, at };
  } else {
    return { op: 'insertEndnote', story, at: Math.max(at, anchor) };
  }
}

/** Only a new footnote takes the cursor into its body. Resolve its length after accepting the revision. */
export function insertedNoteCursor(command: InsertNote, result: Pick<EditResult, 'created'>): Cursor | { story: string; at: 'end' } | undefined {
  if (command.op === 'insertEndnote') return { story: command.story, at: command.at + 1 };
  const story = result.created?.[0];
  if (story) return { story, at: 'end' };
}

export function noteTarget(kind: NoteKind, context?: NoteContext): Cursor | undefined {
  if (kind === 'endnote') {
    const target = context?.endnoteTarget;
    if (target?.story) return target;
  } else if (context?.footnoteTarget) {
    return { story: context.footnoteTarget, at: 0 };
  }
}

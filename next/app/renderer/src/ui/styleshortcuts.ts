// Apply the style named by the engine when its shortcut is free in the current command table.
import { useEffect, useRef, type MutableRefObject } from 'react';
import type { Commands } from './commands';
import { commandOwner, setCommandSource } from './commandowner';
import { shortcutSpecFromEvent } from './style-shortcut-spec';
import type { TextFormatting } from './textformat';
import type { EditCommand } from '../engine';
import { t as tr } from '../i18n';

/** What the key handler needs beyond the text selection: the object selection (InDesign applies a style key to the whole story of the selected text frames and, with nothing selected, changes the default style). */
export type StyleShortcutObjects = {
  /** The document can be edited. */
  editable: boolean;
  /** How many objects are selected (text frames or not). */
  selected: number;
  /** The selected text frames (ids): the ones that hold a story. */
  frames: string[];
  edit: (label: string, commands: EditCommand[]) => unknown;
};

/**
 * A key press that is a style's shortcut applies that style (InDesign 2025, measured: oracle/rules/stylekeys.ko.md and stylekeys-c2.ko.md):
 * to the text selection as a click in the panel does (overrides stay); with text frames selected to the whole story of each; with nothing selected the
 * document's default style changes; with only objects that hold no text (a rectangle) selected nothing happens.
 */
export function useStyleShortcuts(text: TextFormatting, commands: MutableRefObject<Commands>, objects: StyleShortcutObjects) {
  const latest = useRef(text);
  latest.current = text;
  const objectsRef = useRef(objects);
  objectsRef.current = objects;
  useEffect(() => {
    setCommandSource(() => commands.current);
    // capture phase: the story editor stops the keys it does not use; a menu command with the same keys wins (measured in InDesign)
    const onKey = (e: KeyboardEvent) => {
      const t = latest.current, o = objectsRef.current;
      const list = t.info?.styleShortcuts;
      // not while a dialog or menu is open (the keys belong to it)
      if (e.defaultPrevented || !list?.length || !(t.selection || o.editable) || document.querySelector('[role=dialog], .dropdown')) return;
      const el = e.target as HTMLElement | null;
      if (el && el.dataset?.textEditor !== 'true' && (el.tagName === 'INPUT' || el.tagName === 'TEXTAREA' || el.tagName === 'SELECT' || el.isContentEditable)) return;
      const spec = shortcutSpecFromEvent(e);
      if (!spec) return;
      const hit = list.find((row) => row.shortcut === spec);
      if (!hit || commandOwner(spec, commands.current)) return;
      e.preventDefault();
      e.stopPropagation();
      if (t.selection) t.style(hit.kind, hit.id, false);
      else if (o.frames.length) void o.edit(tr('글 스타일'), [{ op: 'applyStyleToFrames', kind: hit.kind, style: hit.id, ids: o.frames, clear: false }]);
      else if (!o.selected) void o.edit(tr('기본 스타일'), [{ op: 'setTextDefaultStyle', kind: hit.kind, style: hit.id }]);
    };
    window.addEventListener('keydown', onKey, true);
    return () => window.removeEventListener('keydown', onKey, true);
  }, [commands]);
}

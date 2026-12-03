// Convert keyboard events and menu shortcuts to the spelling used by the engine.
type KeyLike = { code: string; ctrlKey: boolean; metaKey: boolean; shiftKey: boolean; altKey: boolean };

/** Main-keyboard punctuation a style shortcut can use (measured in InDesign 2025: every one is accepted), by `KeyboardEvent.code`; the spelling is the character. */
const PUNCT: Record<string, string> = {
  Semicolon: ';', Equal: '=', Comma: ',', Minus: '-', Period: '.', Slash: '/', Backquote: '`', BracketLeft: '[', Backslash: '\\', BracketRight: ']', Quote: "'",
};
/** Cursor-movement keys (Insert, Delete and Backspace are refused by InDesign's field). */
const NAV: Record<string, string> = {
  ArrowLeft: 'left', ArrowRight: 'right', ArrowUp: 'up', ArrowDown: 'down', Home: 'home', End: 'end', PageUp: 'pageup', PageDown: 'pagedown',
};

/** `ctrl+alt+num1` for a key event; null for a key that cannot be part of a style shortcut (modifier alone, Enter, Tab...). */
export function shortcutSpecFromEvent(e: KeyLike): string | null {
  const c = e.code;
  let key = '';
  if (/^Numpad[0-9]$/.test(c)) key = `num${c.slice(6)}`;
  else if (c === 'NumpadMultiply') key = 'nummul';
  else if (c === 'NumpadAdd') key = 'numadd';
  else if (c === 'NumpadSubtract') key = 'numsub';
  else if (c === 'NumpadDecimal') key = 'numdot';
  else if (c === 'NumpadDivide') key = 'numdiv';
  else if (/^F([1-9]|1[0-2])$/.test(c)) key = c.toLowerCase();
  else if (/^Key[A-Z]$/.test(c)) key = c.slice(3).toLowerCase();
  else if (/^Digit[0-9]$/.test(c)) key = c.slice(5);
  else if (c === 'Space') key = 'space';
  else if (c in PUNCT) key = PUNCT[c];
  else if (c in NAV) key = NAV[c];
  else return null;
  // Shift does not count with a keypad digit (the engine drops it too: Ctrl+Shift+Num1 is Ctrl+Num1)
  const mods = [(e.ctrlKey || e.metaKey) && 'ctrl', e.shiftKey && !/^num\d$/.test(key) && 'shift', e.altKey && 'alt'].filter(Boolean);
  return [...mods, key].join('+');
}

/** The same spelling for a menu command's key as the menus write it (`Ctrl+Alt+Shift+P`, `Ctrl+=`, `Shift+PageUp`); null for a key a style shortcut cannot be (Esc, Tab, Enter...). */
export function shortcutSpecFromMenuKey(spec: string): string | null {
  const parts = spec.split('+');
  const raw = parts.pop() ?? '';
  const named: Record<string, string> = { Space: 'space', Up: 'up', Down: 'down', Left: 'left', Right: 'right', Home: 'home', End: 'end', PageUp: 'pageup', PageDown: 'pagedown' };
  let key: string | null = null;
  if (/^[A-Za-z]$/.test(raw)) key = raw.toLowerCase();
  else if (/^[0-9]$/.test(raw)) key = raw;
  else if (/^F([1-9]|1[0-2])$/.test(raw)) key = raw.toLowerCase();
  else if (raw in named) key = named[raw];
  else if (Object.values(PUNCT).includes(raw)) key = raw;
  if (key === null) return null;
  const has = (m: string) => parts.includes(m);
  return [...(has('Ctrl') ? ['ctrl'] : []), ...(has('Shift') ? ['shift'] : []), ...(has('Alt') ? ['alt'] : []), key].join('+');
}

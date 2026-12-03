// Renderer types for the shared dialog definitions and engine replies.
export type Row = Record<string, number | boolean | string>;
export type Value = number | boolean | string | Row[];
export type Field = {
  name: string; label?: string; type: 'number' | 'boolean' | 'enum' | 'text' | 'choice' | 'array' | 'color' | 'json' | 'key' | 'writeOnly'; group?: string; min: number; max: number; integer?: boolean;
  unit?: 'length-h' | 'length-v' | 'length-pt' | 'angle' | 'percent'; suffix?: string; hidden?: boolean; radio?: [string, string]; rangeMessage?: string; required?: boolean; maxLength?: number; multiline?: boolean;
  /** text: a hint box shows (code, not translated), the box is monospaced and `rows` high */
  placeholder?: string; mono?: boolean; rows?: number; format?: string;
  /** choice: the value of the empty choice (`none`); text: a prefix of the stored text the box does not show (the IDML placeholder `$ID/`) */
  noneValue?: string; hidePrefix?: string;
  /** shown while (or off while) every field named holds its value, or one of the values listed */
  labelFacing?: string; labelWhen?: { label: string; [field: string]: unknown }; when?: Record<string, unknown>; disabledWhen?: Record<string, unknown>;
  /** enum: the options as a grid of that many buttons a row (a reference point) */
  grid?: number;
  /** enum: only these or the value the dialog opened with (the others are shown off; the engine refuses them) */
  fixedExcept?: string[];
  /** shown but not editable (the engine refuses it too); `disabledNote` says why */
  disabled?: boolean; disabledNote?: string;
  /** an option `native` is shown in its own words (a language's name), not translated */
  options?: (string | { value: string; label: string; native?: boolean; current?: boolean })[];
  /** the label's arguments (`{name}`), each a text of its own */
  labelArgs?: Record<string, string>;
  /** what the engine's refusal of the field means, by its reason (a quotation pair, a word already listed) */
  messages?: Record<string, string>;
  /** a setting of the document: greyed without one (scope app), or not shown then (`hideWithoutDocument`) */
  document?: boolean; hideWithoutDocument?: boolean;
  /** text: a path the engine checks (`folder`: a whole folder that exists; `name`); `choose` labels the button that fills it from a folder window */
  path?: 'folder' | 'name'; choose?: string; chooseTitle?: string;
  /** choice: the list the engine gives on opening (`state.choices[source]`), `none` the label of the empty choice, `custom` the label
   *  of `__custom`, which the engine sets while the values are none of the list's (New Document's [Custom]) */
  source?: string; none?: string; custom?: string;
  /** array: the sub-fields of a row and how many rows it takes */
  fields?: Field[]; minRows?: number; maxRows?: number; addLabel?: string; removeLabel?: string; newRow?: Row;
  /** array: a row editor of ui/dialog-editors.tsx instead of the table of rows */
  editor?: string;
  /** text: not a name the list `unique` names already has (but the dialog's own item's); `uniqueMessage` says so.
   *  array: no two rows alike in the sub-fields `unique` lists (the engine refuses it too, `duplicate`) */
  unique?: string | string[]; uniqueMessage?: string;
  tab?: string;
  /** shown above the fields of every tab (the preset a PDF dialog shows, its name) */
  everyTab?: boolean;
  /** choice: a list box this many rows high instead of a drop-down (Keyboard Shortcuts' commands) */
  size?: number;
  /** array: one row for each item the engine lists (the document's languages, its inks: no rows added, removed or moved, only their open
   *  cells set); a row's sub-field labelled by a cell (`labelFrom`) or with it (`labelArg`, the label's {0}) */
  fixedRows?: boolean; labelFrom?: string; labelArg?: string;
  /** text `"path": "saveFile"`: before a button that needs it (`needs`) the system's save window fills it, starting from this file name */
  saveAs?: string;
  /** text `"path": "openFile"`: before a button that needs it the system's open window of this kind fills it (a file of print presets) */
  openAs?: 'pdfPreset' | 'printPreset';
  /** choice: the empty choice (`none`) is listed only while the engine's list is empty (no printers) */
  noneWhenEmpty?: boolean;
  /** array: `remove`: a row has only its remove button and no row is added here (a list the engine keeps sorted: a user dictionary's words) */
  rowButtons?: 'remove';
};
export type Definition = {
  title: string; /** the undo step's name when it is not the title */ label?: string; style?: 'transform' | 'wide' | 'preferences'; className?: string; fields: Field[];
  note?: string | (string | { text: string; when?: Record<string, unknown>; differs?: string })[]; pagesNote?: string;
  /** the dialog opens again (empty) after a button has applied: a manager of a list of items */
  /** with `keepOpen`: the fields that keep their values when it opens again, and what it says once a button has applied */
  keepValues?: string[]; appliedNote?: string;
  /** the names of the OK and Cancel buttons when they are not OK and Cancel (Convert, Done; "만들기" when the dialog makes something) */
  okLabel?: string; cancelLabel?: string;
  /** OK is off while these fields hold these values, and while the two fields of a pair are equal (the engine refuses both) */
  okDisabledWhen?: Record<string, unknown>; distinct?: [string, string][];
  /** rows a list must have: at least `min` that hold `where`, one of them holding `some` (the engine refuses it too, `tooFew`) */
  rowsCheck?: { field: string; where?: Record<string, unknown>; min?: number; some?: Record<string, unknown>; message?: string }[];
  /** (or only after the buttons listed: TOC Styles' Delete and Load, not OK) */
  keepOpen?: boolean | string[]; buttons?: { label: string; field: string; action?: string; set?: { field: string; value: Value }; disabledWhen?: Record<string, unknown> | Record<string, unknown>[];
    /** a button that closes the dialog and hands the screen something to do instead (New Book's "open an existing book") */
    screen?: string;
    /** off until the engine's preview has something (Print Booklet's Print waits for the plan's sheets, as OK does) */
    needsPreview?: boolean }[];
  /** the text fields a button needs (the engine refuses it without them); one the system's save window fills (`saveAs`) is asked for first */
  needs?: Record<string, string[]>;
  /** a panel of ui/dialog-editors.tsx under the fields that shows what a button that keeps the dialog open answered (a print job sent) */
  status?: string;
  /** the dialog whose field labels the status panel names settings by when this one has no such field (Print Booklet: File ▸ Print's) */
  labelsFrom?: string;
  /** a tab of `summary`: the values of the other tabs' fields, a table each (InDesign's Print Summary; what is off reads "N/A") */
  tabs?: { id: string; label: string; document?: boolean; note?: string; differs?: string; className?: string; summary?: boolean }[];
  /** lines a tab shows under its fields, each while `when` holds (the {names} are the dialog's values): a PDF preset's summary */
  tabNotes?: { tab: string; text: string; when?: Record<string, unknown> }[];
  /** a picture of the values the dialog holds now, drawn by the engine (`dialogPreview`); OK waits until there is one */
  preview?: { title: string; empty: string; pending: string; failed: string; alt: string; notices?: Record<string, string>;
    /** `list`: the engine answers rows (`swatches`: name and percentages) the dialog lists under `count` ("{0} swatches");
     *  `sheets`: the sheets of a print plan (`sheets`: the pages on each and its size), a place without a page named `blank`;
     *  `text`: a line the engine computes (`values` of its answer are the {names} of `text`, in the box `field`); OK does not wait for it;
     *  `panel`: the answer drawn by a panel of ui/dialog-editors.tsx (`panel`: File ▸ Package's plan); OK waits for it and is off while
     *  the answer says so (`okAllowed: false`: the folder cannot be made) */
    kind?: 'list' | 'sheets' | 'text' | 'panel'; count?: string; blank?: string; text?: string; field?: string; panel?: string };
  /** a dialog in stages (File ▸ Package: choose → running → done / failed): the field that holds the stage, the stage that is the form;
   *  in another stage only the status panel shows, with the close button (`closeLabel`) */
  stages?: { field: string; form: string; closeLabel?: string };
  /** `app`: opens without a document (held by the engine process, not a document session); `either`: the document's when one is open */
  scope?: 'app' | 'document' | 'either';
  /** the fields whose values are the units the dialog's lengths are shown in, instead of the ruler units: one field for both directions
   *  (New Document's `unit`) or one each (Preferences: the ruler units it is choosing). A field of the document's is not used without one (scope app). */
  unitFields?: string | { horizontal: string; vertical: string };
  /** the fields whose values make the path the dialog will make (a folder, then a name in it), shown under them */
  pathPreview?: string[];
  /** the groups in this many columns */
  columns?: number;
  /** the question the engine asks when an app request refuses with `code` (the file exists): Yes applies `action` */
  confirm?: { code: string; action: string; title: string; message: string; yes: string; no: string };
  /** what an app request's refusal means, by its code (`bad_name: a:b` → the words of bad_name with the rest as {0}) */
  errors?: Record<string, string>;
};
export type Preview = { ok?: boolean; svg?: string; error?: string; notice?: string | null; font?: string; state?: string; swatches?: { name: string; percentages: number[] }[];
  sheets?: { face: number; size: [number, number]; cells: { name: string | null }[] }[]; values?: Record<string, string | number>;
  /** (a panel's answer: what it draws, and whether OK can go) */
  okAllowed?: boolean; [more: string]: unknown };
export type Choice = { value: string; label: string; [more: string]: unknown };
export type State = {
  dialog: string; values: Record<string, Value>; initial?: Record<string, Value>; drafts: Record<string, string | null>; ids: string[]; scope?: 'app' | 'document';
  context: { facing?: boolean; pages?: number; baseName?: string; tab?: string; [arg: string]: unknown }; choices?: Record<string, Choice[]>;
  /** the question asked (`confirm` of the definition): the name of the file that is there */
  confirm?: { name: string };
  /** what the engine works out of the values now (`computed`): the fields that are off and why (a text of the screen's), and the
   *  choices a field cannot take; the engine refuses both */
  off?: Record<string, string>; offOptions?: Record<string, string[]>;
} | null;
export type Units = { horizontal: string; vertical: string };

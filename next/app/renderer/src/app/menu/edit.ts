import type { AppContext } from '../context';
import type { Handlers } from '../../ui/handlers';
import { actionLabel, t as tr } from '../../i18n';
import { findItem } from '../../ui/overlay';
import { lastStepRepeat } from '../../ui/steprepeat';
import { tableClipOf } from '../../ui/tables';

export function editCommands({
  doc, editable, textSelection, textActions, tableSel, setTableClip, selectedIds,
  copyObjectSelection, objectClip, pasteObjects, selection, store, selectAll, setFindOpen,
  runEdit, editState, undo, redo, flash,
}: AppContext): Handlers {
  const has = !!doc;
  return {
    'edit.selectAll': { run: textSelection ? ()=>textActions.current?.selectAll() : has ? selectAll : undefined },
    'edit.findChange': {run:editable?()=>setFindOpen(true):undefined},
    'edit.copy': textSelection ? { run: textSelection.start!==textSelection.end ? ()=>textActions.current?.clipboard('copy') : undefined }
      : tableSel ? { run: tableClipOf(tableSel) ? () => setTableClip(tableClipOf(tableSel)) : undefined }
      : { run: has && selectedIds().length ? () => void copyObjectSelection(false) : undefined },
    'edit.cut': textSelection ? { run: editable && textSelection.start!==textSelection.end ? ()=>textActions.current?.clipboard('cut') : undefined }
      : { run: editable && !tableSel && selectedIds().length ? () => void copyObjectSelection(true) : undefined },
    'edit.paste': textSelection ? { run: editable ? ()=>textActions.current?.clipboard('paste') : undefined }
      : { run: editable && objectClip && !tableSel ? () => void pasteObjects('paste') : undefined },
    'edit.pasteNoFormat': { run: editable && textSelection ? () => textActions.current?.clipboard('pastePlain') : undefined },
    'edit.pasteInPlace': { run: editable && objectClip && !textSelection && !tableSel ? () => void pasteObjects('inPlace') : undefined },
    'edit.pasteInto': { run: editable && objectClip && !textSelection && !tableSel && selection.length === 1 && !selection[0].content
      && ['rectangle', 'oval', 'polygon'].includes(findItem(store.peek(selection[0].page), selection[0].id)?.item.kind ?? '') ? () => void pasteObjects('into') : undefined },
    // Edit ▸ Duplicate copies by the offset Step and Repeat last used (ui/steprepeat.tsx)
    'edit.duplicate': { run: editable && !textSelection && !tableSel && selectedIds().length
      ? () => { const s = lastStepRepeat(); void runEdit(tr('복제'), [{ op: 'duplicate', ids: selectedIds(), by: [s.h, s.v] }]); } : undefined },
    'edit.stepRepeat': { run: editable && !textSelection && !tableSel && selectedIds().length ? () => { void window.folio.request({cmd:'openDialog',dialog:'stepRepeat',ids:selectedIds()}).then(({header})=>{if(!header.ok)flash(String(header.error));}); } : undefined },
    'edit.undo': { label: editState.undo ? tr('{0} 실행 취소', {0: actionLabel(editState.undo)}) : tr('실행 취소'), run: editable && editState.undo ? undo : undefined },
    'edit.redo': { label: editState.redo ? tr('{0} 다시 실행', {0: actionLabel(editState.redo)}) : tr('다시 실행'), run: editable && editState.redo ? redo : undefined },
  };
}

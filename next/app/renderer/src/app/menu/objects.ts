import type { AppContext } from '../context';
import type { Handlers } from '../../ui/handlers';
import { t as tr } from '../../i18n';
import { cornerTargets } from '../../ui/corners';
import { blendTargets } from '../../ui/effects';
import type { FxPage } from '../../ui/effectsdialog';
import { findItem } from '../../ui/overlay';
import { frameTargets } from '../../ui/textframeoptions';
import { transformCommands } from './transforms';

export function strokeWeightCommands({ selectedIds, selection, store, editable, runEdit }: AppContext): Handlers {
  // right-click ▸ Stroke Weight: the selection's stroke weight (as the Stroke panel sets it)
  const ids = selectedIds(), first = selection[0] && !selection[0].content ? findItem(store.peek(selection[0].page), selection[0].id)?.item : undefined;
  const weights: [number, string][] = [[0, '0Pt'], [0.25, '025Pt'], [0.5, '05Pt'], [0.75, '075Pt'], [1, '1Pt'], [2, '2Pt'], [3, '3Pt'], [4, '4Pt'], [5, '5Pt'],
    [6, '6Pt'], [7, '7Pt'], [8, '8Pt'], [9, '9Pt'], [10, '10Pt']];
  return Object.fromEntries(weights.map(([w, k]) => [`id.ctx.layoutObject.strokeWeight.${k}`, {
    run: editable && ids.length ? () => runEdit(tr('획 두께'), [{ op: 'setPaint', ids, strokeWeight: w }]) : undefined,
    checked: !!first && Math.abs(first.stroke.weight - w) < 1e-9,
  }]));
}

function effectCommands({ editable, selection, store, setFxDialog, setLightDialog }: AppContext): Handlers {
  // Object ▸ Effects: the dialog on that effect's page
  const open = (page: FxPage) => ({ run: editable && selection.length && blendTargets(selection, (pg) => store.peek(pg)).length === selection.length ? () => setFxDialog({ page }) : undefined });
  return {
    'object.effects': open('transparency'), 'id.object.effects.transparency': open('transparency'), 'object.dropShadow': open('dropShadow'),
    'id.object.effects.innerShadow': open('innerShadow'), 'id.object.effects.outerGlow': open('outerGlow'), 'id.object.effects.innerGlow': open('innerGlow'),
    'id.object.effects.bevelAndEmboss': open('bevelAndEmboss'), 'id.object.effects.satin': open('satin'), 'id.object.effects.basicFeather': open('basicFeather'),
    'id.object.effects.directionalFeather': open('directionalFeather'), 'id.object.effects.gradientFeather': open('gradientFeather'),
    'id.object.effects.globalLight': { run: editable ? () => setLightDialog(true) : undefined },
  };
}

export function objectCommands(context: AppContext): Handlers {
  const {
    editable, selectedIds, runEdit, setSelection, spreadAll, selection, store, setDialog,
    selectedGroup, layerEditing, framedId, arrange,
  } = context;
  return {
    'object.lock': { run: editable && selectedIds().length ? () => { runEdit(tr('잠금'), selectedIds().map((id) => ({ op: 'setItem' as const, id, locked: true }))); setSelection([]); } : undefined },
    'object.unlockAll': { run: editable && spreadAll().some((it) => it.locked) ? () => runEdit(tr('펼침면의 모두 잠금 해제'), spreadAll().filter((it) => it.locked).map((it) => ({ op: 'setItem' as const, id: it.id, locked: false }))) : undefined },
    ...transformCommands(context),
    'object.hide': { run: editable && selectedIds().length ? () => { runEdit(tr('숨기기'), selectedIds().map((id) => ({ op: 'setItem' as const, id, visible: false }))); setSelection([]); } : undefined },
    'object.showAll': { run: editable && spreadAll().some((it) => !it.visible) ? () => runEdit(tr('펼침면의 모두 표시'), spreadAll().filter((it) => !it.visible).map((it) => ({ op: 'setItem' as const, id: it.id, visible: true }))) : undefined },
    'object.textFrameOptions': { run: editable && selection.length && frameTargets(selection, (pg) => store.peek(pg)).length === selection.length ? () => void window.folio.request({ cmd: 'openDialog', dialog: 'textFrameOptions', ids: frameTargets(selection, (pg) => store.peek(pg)).map((it) => it.id) }) : undefined },
    ...effectCommands(context),
    'object.cornerOptions': { run: editable && cornerTargets(selection, (pg) => store.peek(pg)).length === selection.length && selection.length ? () => setDialog('corners') : undefined },
    'object.group': { run: editable && selectedIds().length >= 2 ? () => runEdit(tr('그룹'), [{ op: 'group', ids: selectedIds() }]) : undefined },
    'object.ungroup': { run: editable && selectedGroup() ? () => {
      const g = selectedGroup()!;
      runEdit(tr('그룹 해제'), [{ op: 'ungroup', id: g.item.id, rememberLayers: layerEditing.ungroupRemembers }]).then((r) => { if (r) setSelection(g.item.children.map((c) => ({ page: g.page, id: c.id, content: false }))); });
    } : undefined },
    'object.fillProportional': { run: editable && framedId() ? () => runEdit(tr('프레임을 비율에 맞게 채우기'), [{ op: 'fit', id: framedId()!, how: 'fill' }]) : undefined },
    'object.fitProportional': { run: editable && framedId() ? () => runEdit(tr('내용을 비율에 맞게 맞추기'), [{ op: 'fit', id: framedId()!, how: 'proportionally' }]) : undefined },
    'object.fitContentFrame': { run: editable && framedId() ? () => runEdit(tr('내용을 프레임에 맞추기'), [{ op: 'fit', id: framedId()!, how: 'contentToFrame' }]) : undefined },
    'object.fitFrameContent': { run: editable && framedId() ? () => runEdit(tr('프레임을 내용에 맞추기'), [{ op: 'fit', id: framedId()!, how: 'frameToContent' }]) : undefined },
    'object.centerContent': { run: editable && framedId() ? () => runEdit(tr('내용 가운데 배치'), [{ op: 'fit', id: framedId()!, how: 'center' }]) : undefined },
    'object.bringFront': { run: editable && selectedIds().length ? () => arrange('front') : undefined },
    'object.forward': { run: editable && selectedIds().length ? () => arrange('forward') : undefined },
    'object.backward': { run: editable && selectedIds().length ? () => arrange('backward') : undefined },
    'object.sendBack': { run: editable && selectedIds().length ? () => arrange('back') : undefined },
  };
}

export function objectSelectionCommands({
  selection, doc, selectContainer, selectContent, selectStep, selectedInGroup, groupStep,
}: AppContext): Handlers {
  const has = !!doc;
  return {
    'object.selectContainer': { run: selection.length ? selectContainer : undefined },
    'object.selectContent': { run: selection.length ? selectContent : undefined },
    'object.selectAbove': { run: has ? () => selectStep(1, true) : undefined },
    'object.selectNextAbove': { run: has ? () => selectStep(1, false) : undefined },
    'object.selectNextInGroup': { run: selectedInGroup ? () => groupStep(1) : undefined },
    'object.selectPrevInGroup': { run: selectedInGroup ? () => groupStep(-1) : undefined },
    'object.selectNextBelow': { run: has ? () => selectStep(-1, false) : undefined },
    'object.selectBelow': { run: has ? () => selectStep(-1, true) : undefined },
  };
}

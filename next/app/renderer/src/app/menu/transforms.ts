import type { AppContext } from '../context';
import type { Handlers } from '../../ui/handlers';
import { t as tr } from '../../i18n';
import { findItem } from '../../ui/overlay';
import { scaleAdjust } from '../../ui/transformmenu';
import type { TransformKind } from '../../ui/transformdialogs';
import { anchorOf } from '../shared';

export function transformCommands({
  selectedIds, editable, textSelection, tableSel, runEdit, refPoint, openTransformDialog,
}: AppContext): Handlers {
  // Object ▸ Transform: the selection turned or mirrored about the reference point, as the
  // control panel's buttons do (oracle basic-transform-menu)
  const ids = selectedIds(), on = editable && !textSelection && !tableSel && ids.length > 0;
  const turn = (by: number) => ({ run: on ? () => runEdit(tr('회전'), [{ op: 'rotate' as const, ids, by, anchor: anchorOf(refPoint) }]) : undefined });
  const flip = (axis: 'horizontal' | 'vertical') => ({ run: on
    ? () => runEdit(axis === 'horizontal' ? tr('가로로 뒤집기') : tr('세로로 뒤집기'), [{ op: 'flip' as const, ids, axis, anchor: anchorOf(refPoint) }]) : undefined });
  // Transform Again repeats the last move, rotation, scale or flip (oracle basic-transform-again)
  const again = (sequence: boolean, individually: boolean) => ({ run: on
    ? () => runEdit(tr('다시 변형'), [{ op: 'transformAgain' as const, ids, sequence, individually }]) : undefined });
  const open = (kind: TransformKind, ok = true) => ({ run: on && ok ? () => openTransformDialog({ kind, ids }) : undefined, why: on && !ok ? tr('개체를 하나만 고르세요.') : undefined });
  return {
    'object.move': open('move'), 'id.object.transform.scale': open('scale', ids.length === 1), 'id.object.transform.rotate': open('rotate'), 'id.object.transform.shear': open('shear'),
    'object.transformAgain': again(false, false), 'object.transformSequenceAgain': again(true, false),
    'id.object.transformAgain.transformAgainIndividually': again(false, true), 'id.object.transformAgain.transformSequenceAgainIndividually': again(true, true),
    'id.object.transform.rotate90DegCw': turn(-90), 'id.object.transform.rotate90DegCcw': turn(90), 'id.object.transform.rotate180Deg': turn(180),
    'id.object.transform.flipHorizontal': flip('horizontal'), 'id.object.transform.flipVertical': flip('vertical'),
  };
}

// The scale shortcuts transform both frame and contents about the reference point.
export function scaleKeyCommands({
  selectedIds, editable, textSelection, tableSel, runEdit, refPoint,
}: AppContext): Handlers {
  const ids = selectedIds(), on = editable && !textSelection && !tableSel && ids.length > 0;
  const scale = (f: number) => ({ fallThrough: true, run: on ? () => runEdit(tr('크기 조정'), ids.map((id) => ({ op: 'scale' as const, id, sx: f, sy: f, anchor: anchorOf(refPoint), adjust: scaleAdjust() }))) : undefined });
  return { 'object.key.scaleUp': scale(1.01), 'object.key.scaleDown': scale(0.99), 'object.key.scaleUp5': scale(1.05), 'object.key.scaleDown5': scale(0.95) };
}

// The size shortcuts resize the frame around the same point and preserve content size.
export function sizeKeyCommands({
  selection, editable, textSelection, tableSel, runEdit, refPoint, store,
}: AppContext): Handlers {
  const sel = selection.filter((s) => !s.content), on = editable && !textSelection && !tableSel && sel.length > 0;
  const size = (f: number) => ({ fallThrough: true, run: on ? () => runEdit(tr('크기 조정'), sel.flatMap((s) => {
    const it = findItem(store.peek(s.page), s.id)?.item;
    if (!it) return [];
    const m = it.transform, w = (it.inner[2] - it.inner[0]) * Math.hypot(m[0], m[1]), h = (it.inner[3] - it.inner[1]) * Math.hypot(m[2], m[3]);
    return [{ op: 'resize' as const, id: s.id, size: [w * f, h * f] as [number, number], anchor: anchorOf(refPoint), includeStroke: false }];
  })) : undefined });
  return { 'object.key.sizeUp': size(1.01), 'object.key.sizeDown': size(0.99), 'object.key.sizeUp5': size(1.05), 'object.key.sizeDown5': size(0.95) };
}

import {tr} from '../i18n';

const KIND_LABEL: Record<string, string> = { get textFrame() { return tr("텍스트 프레임"); }, get rectangle() { return tr("사각형"); }, get oval() { return tr("타원"); }, get polygon() { return tr("다각형"); }, get line() { return tr("선"); }, get group() { return tr("그룹"); }, get other() { return tr("개체"); } };

export function itemKindLabel(kind:string) {
  return KIND_LABEL[kind];
}

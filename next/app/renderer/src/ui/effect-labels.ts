import { t as tr } from '../i18n';
import type { BlendLevel } from '../inspect';

export const MODES = ['Normal', 'Multiply', 'Screen', 'Overlay', 'SoftLight', 'HardLight', 'ColorDodge', 'ColorBurn',
  'Darken', 'Lighten', 'Difference', 'Exclusion', 'Hue', 'Saturation', 'Color', 'Luminosity'] as const;
export const modeLabel = (m: string) => ({
  Normal: tr('표준'), Multiply: tr('곱하기'), Screen: tr('스크린'), Overlay: tr('오버레이'), SoftLight: tr('소프트 라이트'),
  HardLight: tr('하드 라이트'), ColorDodge: tr('색상 닷지'), ColorBurn: tr('색상 번'), Darken: tr('어둡게 하기'),
  Lighten: tr('밝게 하기'), Difference: tr('차이'), Exclusion: tr('제외'), Hue: tr('색조'), Saturation: tr('채도'),
  Color: tr('색상'), Luminosity: tr('광도'),
} as Record<string, string>)[m] ?? m;
export const levelLabel = (l: BlendLevel) => ({ object: tr('개체'), stroke: tr('획'), fill: tr('칠'), text: tr('텍스트'), graphic: tr('그래픽') })[l];

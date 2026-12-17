// 모양 설정을 창에 반영한다. 투명 효과를 끄면 html[data-transparency=off]가 붙고, 설정 CSS가 창 바탕을 불투명하게 바꾼다.
// 앱이 뜰 때 한 번 읽어 맞추고(index.ts가 모듈을 불러올 때), 바꿀 때마다 즉시 바꾼다.
import { readAppSettings } from '../../app_store/api';

export function applyTransparency(transparent: boolean): void {
  document.documentElement.dataset.transparency = transparent ? 'on' : 'off';
}

export function bootAppearance(): void {
  void readAppSettings()
    .then((s) => applyTransparency(s.appearance.transparency))
    .catch(() => applyTransparency(true));
}

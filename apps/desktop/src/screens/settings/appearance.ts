// 모양 설정을 창에 반영한다. 창 바탕(--glass)은 창 흐림(macOS vibrancy) 위에 얹는 어두운 면이고, 그 불투명도를 여기서 정한다.
// 투명 효과를 끄면 불투명한 바탕, 켜면 투명도(0~100)에 따른 반투명 바탕이다. html[data-transparency]도 붙인다.
// 앱이 뜰 때 한 번 읽어 맞추고(index.ts가 모듈을 불러올 때), 바꿀 때마다 즉시 바꾼다.
import { readAppSettings } from '../../app_store/api';
import { DEFAULT_APP_SETTINGS, type AppSettings } from '../../app_store/files';

/** 투명도 0은 불투명(1), 100은 가장 많이 비침(0.6). 기본 15가 예전 고정값 0.94다. */
export function glassAlpha(level: number): number {
  const l = Math.min(100, Math.max(0, Number.isFinite(level) ? level : DEFAULT_APP_SETTINGS.appearance.glassLevel));
  return Math.round((1 - (0.4 * l) / 100) * 1000) / 1000;
}

export function applyAppearance(a: Pick<AppSettings['appearance'], 'transparency' | 'glassLevel'>): void {
  const root = document.documentElement;
  root.dataset.transparency = a.transparency ? 'on' : 'off';
  root.style.setProperty('--glass', a.transparency ? `rgba(16, 16, 16, ${glassAlpha(a.glassLevel)})` : '#101010');
}

export function bootAppearance(): void {
  void readAppSettings()
    .then((s) => applyAppearance(s.appearance))
    .catch(() => applyAppearance(DEFAULT_APP_SETTINGS.appearance));
}

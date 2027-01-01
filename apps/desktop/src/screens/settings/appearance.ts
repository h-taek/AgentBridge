// 모양 설정을 창에 반영한다. 창 바탕(--glass)은 창 흐림(macOS vibrancy) 위에 얹는 어두운 면이고, 그 불투명도를 여기서 정한다.
// 투명 효과를 끄면 창 흐림을 걷고(glass_set) 불투명한 바탕, 켜면 투명도(0~100)에 따른 반투명 바탕이다. html[data-transparency]도 붙인다.
// 앱이 뜰 때 한 번 읽어 맞추고(index.ts가 모듈을 불러올 때), 바꿀 때마다 즉시 바꾼다.
import { onAppSettings, readAppSettings } from '../../app_store/api';
import { hostOs } from '@ergane/ui/platform';
import { DEFAULT_APP_SETTINGS, type AppSettings } from '../../app_store/files';
import { call } from '../../invoke';
import { applyMonoFont } from '../../ui/monoFont';

/** 투명도 0은 불투명(1), 100은 가장 많이 비침(0.6). 기본 15가 예전 고정값 0.94다. */
export function glassAlpha(level: number): number {
  const l = Math.min(100, Math.max(0, Number.isFinite(level) ? level : DEFAULT_APP_SETTINGS.appearance.glassLevel));
  return Math.round((1 - (0.4 * l) / 100) * 1000) / 1000;
}

/** 창에 마지막으로 알린 흐림 상태. 투명도 막대를 끄는 동안 같은 값을 거듭 보내지 않는다. */
let glassOn: boolean | undefined;

export function applyAppearance(a: Pick<AppSettings['appearance'], 'transparency' | 'glassLevel'>): void {
  const root = document.documentElement;
  const transparency = hostOs === 'macos' && a.transparency;
  root.dataset.transparency = transparency ? 'on' : 'off';
  root.style.setProperty('--glass', transparency ? `rgba(16, 16, 16, ${glassAlpha(a.glassLevel)})` : '#101010');
  if (hostOs === 'macos' && transparency !== glassOn) {
    glassOn = transparency;
    void call('glass_set', { on: transparency }).catch(() => undefined);
  }
}

/**
 * 편집기·diff와 md 미리보기의 글자 크기·줄 높이를 CSS 변수로 건다(--editor-*, --preview-*). 터미널은 xterm 옵션이라 세션
 * 탭이 따로 맞춘다. 바뀌면 'ergane:typography'를 알려 편집기가 줄 높이를 다시 재게 한다.
 */
export function applyTypography(s: Pick<AppSettings, 'editor' | 'preview' | 'font'>): void {
  void applyMonoFont(s.font);
  const st = document.documentElement.style;
  st.setProperty('--editor-font-size', `${s.editor.fontSize}px`);
  st.setProperty('--editor-line-height', String(s.editor.lineHeight));
  st.setProperty('--preview-font-size', `${s.preview.fontSize}px`);
  st.setProperty('--preview-line-height', String(s.preview.lineHeight));
  window.dispatchEvent(new Event('ergane:typography'));
}

export function bootAppearance(): void {
  void readAppSettings()
    .then((s) => {
      applyAppearance(s.appearance);
      applyTypography(s);
    })
    .catch(() => {
      applyAppearance(DEFAULT_APP_SETTINGS.appearance);
      applyTypography(DEFAULT_APP_SETTINGS);
    });
  onAppSettings((s) => applyTypography(s));
}

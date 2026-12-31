// 화면 배율(⌘= · ⌘− · ⌘0). 웹 브라우저처럼 앱 화면 전체(새 창 포함)를 키우고 줄이며, 마지막 배율을 앱 설정에 두어 다음에 열 때도 그대로 쓴다.
// 브라우저 탭은 메인 웹뷰 위에 따로 뜬 웹뷰라, 그 자리(CSS 픽셀)를 창 좌표로 보낼 때 이 배율을 곱한다(tabs/browser/api.ts).
import { invoke } from '@tauri-apps/api/core';
import { getCurrentWebview } from '@tauri-apps/api/webview';
import { readAppSettings } from '../app_store/api';
import { updateApp } from '../screens/settings/data';
import { state } from '../state/store';
import { setZoomLevel, zoom } from '../ui/zoomLevel';

/** Chrome의 배율 단계 중 앱 화면에 쓸 만한 범위. */
export const ZOOM_STEPS = [0.5, 0.67, 0.75, 0.8, 0.9, 1, 1.1, 1.25, 1.5, 1.75, 2];
/** 기본 배율. 처음 열 때와 ⌘0이 이 값이다. */
export const DEFAULT_ZOOM = 0.9;

/** 지금 배율에서 한 단계 위(1)나 아래(-1). 단계 사이 값이면 그 방향의 가장 가까운 단계로 간다. 끝에서는 그대로다. */
export function nextZoom(current: number, dir: 1 | -1): number {
  if (dir > 0) return ZOOM_STEPS.find((z) => z > current + 1e-6) ?? ZOOM_STEPS[ZOOM_STEPS.length - 1];
  return [...ZOOM_STEPS].reverse().find((z) => z < current - 1e-6) ?? ZOOM_STEPS[0];
}

/** 저장된 값을 단계 범위 안의 수로 맞춘다. 수가 아니면 기본 배율. */
export function clampZoom(value: unknown): number {
  if (typeof value !== 'number' || !Number.isFinite(value)) return DEFAULT_ZOOM;
  return Math.max(ZOOM_STEPS[0], Math.min(ZOOM_STEPS[ZOOM_STEPS.length - 1], value));
}

/** 그 웹뷰에 지금 배율을 건다. 새 창을 열 때도 쓴다. */
export const applyZoomTo = (label: string): Promise<void> =>
  invoke<void>('plugin:webview|set_webview_zoom', { label, value: zoom() }).catch(() => undefined);

async function apply(z: number): Promise<void> {
  await getCurrentWebview().setZoom(z);
  setZoomLevel(z);
  await Promise.all(state.windows.map((w) => applyZoomTo(`win-${w.id}`)));
  // 네이티브 신호등 옆 자리처럼 배율과 상관없이 고정된 것에 맞출 때 CSS가 나눠 쓴다(theme.css --tl-*).
  document.documentElement.style.setProperty('--zoom', String(z));
}

/** 앱을 열 때 저장된 배율을 건다. */
export async function startZoom(): Promise<void> {
  const z = clampZoom((await readAppSettings()).zoom);
  if (z !== 1) await apply(z);
}

/** 배율을 바꾸고 저장한다. dir 0은 기본 배율로 되돌린다. */
export async function stepZoom(dir: 1 | -1 | 0): Promise<void> {
  const z = dir === 0 ? DEFAULT_ZOOM : nextZoom(zoom(), dir);
  if (z === zoom()) return;
  await apply(z);
  await updateApp((s) => ({ ...s, zoom: z }));
}

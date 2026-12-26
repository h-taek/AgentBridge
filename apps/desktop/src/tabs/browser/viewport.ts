import { createSignal } from 'solid-js';
import * as api from './api';

export type Viewport = { kind: 'responsive' } | { kind: 'size'; width: number; height: number; mobile: boolean };
export type ColorScheme = 'light' | 'dark' | 'system';

const viewports = new Map<string, ReturnType<typeof createSignal<Viewport>>>();
const schemes = new Map<string, ReturnType<typeof createSignal<ColorScheme>>>();
const responsive: Viewport = { kind: 'responsive' };

function state<T>(map: Map<string, ReturnType<typeof createSignal<T>>>, id: string, initial: T) {
  let signal = map.get(id);
  if (!signal) {
    signal = createSignal(initial);
    map.set(id, signal);
  }
  return signal;
}

export const viewportOf = (tabId: string): Viewport => state(viewports, tabId, responsive)[0]();
export const colorSchemeOf = (tabId: string): ColorScheme => state(schemes, tabId, 'system')[0]();

export async function setViewport(tabId: string, v: Viewport, scheme: ColorScheme = colorSchemeOf(tabId)): Promise<void> {
  await api.setEmulation(tabId, {
    width: v.kind === 'size' ? v.width : null,
    height: v.kind === 'size' ? v.height : null,
    mobile: v.kind === 'size' && v.mobile,
    colorScheme: scheme,
  });
  state(viewports, tabId, responsive)[1](v);
  state(schemes, tabId, 'system')[1](scheme);
}

export function presetViewport(width: number, height: number): Viewport {
  return { kind: 'size', width, height, mobile: width < 768 };
}

/** 뷰포트 메뉴의 비율과 그 안의 px 크기(spec/02 6.3절). 4:3 · 16:10 · 16:9는 같은 폭 다섯을 둔다. */
export const VIEWPORT_GROUPS: { id: string; sizes: [number, number][] }[] = [
  { id: 'mobile', sizes: [[360, 800], [390, 844], [412, 915], [440, 956]] },
  { id: 'tablet', sizes: [[768, 1024], [820, 1180], [1024, 1366]] },
  { id: '4:3', sizes: [[1280, 960], [1440, 1080], [1920, 1440], [2560, 1920], [3840, 2880]] },
  { id: '16:10', sizes: [[1280, 800], [1440, 900], [1920, 1200], [2560, 1600], [3840, 2400]] },
  { id: '16:9', sizes: [[1280, 720], [1440, 810], [1920, 1080], [2560, 1440], [3840, 2160]] },
];

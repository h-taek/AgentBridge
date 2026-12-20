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

export const VIEWPORT_PRESETS = [
  { id: 'responsive', viewport: { kind: 'responsive' } as const },
  { id: 'mobile', viewport: { kind: 'size', width: 375, height: 812, mobile: true } as const },
  { id: 'tablet', viewport: { kind: 'size', width: 768, height: 1024, mobile: false } as const },
  { id: 'wide4', viewport: { kind: 'size', width: 1024, height: 768, mobile: false } as const },
  { id: 'wide16', viewport: { kind: 'size', width: 1280, height: 800, mobile: false } as const },
];

export function presetViewport(width: number, height: number): Viewport {
  return { kind: 'size', width, height, mobile: width < 768 };
}

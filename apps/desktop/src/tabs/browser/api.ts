// 백엔드 `browser_*` 명령의 형 있는 감싸기(계획 3.1절)와 그 이벤트 채널. 일반 웹 페이지를 띄우는 자식 웹뷰가 대상이다.
import { Channel } from '@tauri-apps/api/core';
import { call } from '../../invoke';

export interface Bounds {
  x: number;
  y: number;
  width: number;
  height: number;
}

export interface WebState {
  url: string | null;
  title: string;
  canGoBack: boolean;
  canGoForward: boolean;
  loading: boolean;
}

export type BrowserEvent =
  | { type: 'load'; id: string; phase: 'started' | 'finished'; url: string }
  | { type: 'title'; id: string; title: string }
  | { type: 'pick'; id: string; msg: unknown }
  | { type: 'pickTooLarge'; id: string }
  | { type: 'dead'; id: string };

const listeners = new Set<(e: BrowserEvent) => void>();
let subscribed: Promise<void> | null = null;

/** 문서 하나에 채널 하나다. 백엔드는 새 구독마다 앞 문서의 탭 웹뷰를 모두 닫는다(browser/mod.rs). */
export function subscribe(): Promise<void> {
  subscribed ??= (() => {
    const channel = new Channel<BrowserEvent>();
    channel.onmessage = (e) => {
      for (const fn of [...listeners]) fn(e);
    };
    return call<void>('browser_subscribe', { channel });
  })();
  return subscribed;
}

/** 이 탭 웹뷰의 이벤트만 받는다. 돌려받은 함수로 뗀다. */
export function onEvents(id: string, fn: (e: BrowserEvent) => void): () => void {
  const filtered = (e: BrowserEvent) => {
    if (e.id === id) fn(e);
  };
  listeners.add(filtered);
  return () => listeners.delete(filtered);
}

export const open = (o: { id: string; url: string; bounds: Bounds; visible: boolean; radius: number; pickScript: string }) =>
  call<void>('browser_open', o);
export const setBounds = (id: string, bounds: Bounds) => call<void>('browser_set_bounds', { id, bounds });
export const setVisible = (id: string, visible: boolean) => call<void>('browser_set_visible', { id, visible });
export const navigate = (id: string, url: string) => call<void>('browser_navigate', { id, url });
export const reload = (id: string) => call<void>('browser_reload', { id });
export const history = (id: string, dir: -1 | 1) => call<void>('browser_history', { id, dir });
export const setPick = (id: string, on: boolean) => call<void>('browser_set_pick', { id, on });
export const state = (id: string) => call<WebState>('browser_state', { id });
/** 지금 보이는 모습의 PNG(base64). */
export const snapshot = (id: string) => call<string>('browser_snapshot', { id });
export const close = (id: string) => call<void>('browser_close', { id });

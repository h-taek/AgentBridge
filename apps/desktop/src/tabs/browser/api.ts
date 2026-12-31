// 백엔드 `browser_*` 명령의 형 있는 감싸기(계획 3.1절)와 그 이벤트 채널. 일반 웹 페이지를 띄우는 자식 웹뷰가 대상이다.
import { Channel } from '@tauri-apps/api/core';
import { withGeneration } from '../../documentGeneration';
import { call as invoke } from '../../invoke';
import { zoom } from '../../ui/zoomLevel';
import { startDialogEvents } from './agent/dialog';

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
  /** 불러온 정도 0~1. */
  progress: number;
}

export type BrowserEvent =
  | { type: 'load'; id: string; phase: 'started' | 'finished'; url: string }
  | { type: 'title'; id: string; title: string }
  | { type: 'world'; id: string; msg: unknown }
  | { type: 'dead'; id: string }
  /** 사용자가 이 탭의 페이지를 눌렀다(에이전트의 클릭은 오지 않는다). */
  | { type: 'pressed'; id: string }
  /** 페이지가 탭 자리 안에 놓인 곳(창 좌표)과 보이는 배율(뷰포트 축소와 사이트별 배율을 합친 값). */
  | { type: 'layout'; id: string; x: number; y: number; zoom: number }
  /** 새 문서의 첫 장이 그려졌다. 가려진 탭이면 다시 보일 때 온다. */
  | { type: 'painted'; id: string }
  /** 메인 프레임 이동을 시작했다(진행 막대를 켠다). */
  | { type: 'navStart'; id: string }
  /** 메인 프레임 이동이 실패했다(취소는 오지 않는다). `message`는 웹 엔진의 오류 문구다. */
  | { type: 'failed'; id: string; domain: string; code: number; message: string; url: string | null }
  /** 이 탭의 페이지가 새 창을 열었다. 웹뷰(`popup`)는 이미 있다. */
  | { type: 'popup'; id: string; popup: string; link: boolean }
  /** 이 탭의 페이지가 자기 창을 닫았다(`window.close`). */
  | { type: 'closed'; id: string };

const listeners = new Set<(e: BrowserEvent) => void>();
let subscribed: Promise<void> | null = null;

/** 문서 하나에 채널 하나다. 백엔드는 새 구독마다 앞 문서의 탭 웹뷰를 모두 닫는다(browser/mod.rs). */
export function subscribe(): Promise<void> {
  subscribed ??= (() => {
    const channel = new Channel<BrowserEvent>();
    channel.onmessage = (e) => {
      for (const fn of [...listeners]) fn(e);
    };
    return invoke<void>('browser_subscribe', { channel });
  })();
  return subscribed;
}

/** 모든 탭 웹뷰의 이벤트를 받는다. */
export function onAnyEvent(fn: (e: BrowserEvent) => void): void {
  listeners.add(fn);
}

/** 페이지가 새 창으로 열어 웹뷰가 이미 있는 탭. 탭 몸체가 넘겨받을 때까지 둔다. */
const born = new Set<string>();
export const markBorn = (id: string): void => void born.add(id);
export const isBorn = (id: string): boolean => born.has(id);
export const takeBorn = (id: string): boolean => born.delete(id);

/** 이 탭 웹뷰의 이벤트만 받는다. 돌려받은 함수로 뗀다. */
export function onEvents(id: string, fn: (e: BrowserEvent) => void): () => void {
  const filtered = (e: BrowserEvent) => {
    if (e.id === id) fn(e);
  };
  listeners.add(filtered);
  return () => listeners.delete(filtered);
}

/** 탭 자리(앱 화면의 CSS 픽셀)를 창 좌표로 바꾼다. 앱 화면이 화면 배율만큼 커져 있으면 그만큼 곱한다. */
const toWindow = (b: Bounds): Bounds => {
  const z = zoom();
  return z === 1 ? b : { x: b.x * z, y: b.y * z, width: b.width * z, height: b.height * z };
};

export const open = (o: { id: string; window: string | null; url: string; bounds: Bounds; visible: boolean; radius: number; worldScript?: string; pageScript?: string }) =>
  startDialogEvents().then(() => withGeneration((generation) => invoke<void>('browser_open', { generation, ...o, bounds: toWindow(o.bounds), radius: o.radius * zoom() })));
/** 자리·보임 요청은 번호를 싣는다. 번호가 이미 받은 것보다 작은 늦은 요청은 백엔드가 버린다(빠른 탭 전환에서 숨긴 웹뷰가 다시 보이지 않게). */
export const setBounds = (id: string, bounds: Bounds, seq: number) => invoke<void>('browser_set_bounds', { id, bounds: toWindow(bounds), seq });
/** `live`면 가려도 페이지를 숨기지 않고 창 밖 자리에 두어 계속 그리게 한다(에이전트가 다루는 탭). */
export const setVisible = (id: string, visible: boolean, live: boolean, seq: number) => invoke<void>('browser_set_visible', { id, visible, live, seq });
/** 탭 웹뷰를 다른 창(새 창의 id, 메인 창이면 null)으로 옮긴다. 페이지는 다시 불러오지 않는다. */
export const move = (id: string, window: string | null, radius: number) => invoke<void>('browser_move', { id, window, radius: radius * zoom() });
export const navigate = (id: string, url: string) => invoke<void>('browser_navigate', { id, url });
/** 페이지 배율. `scale`은 1이 100%(0.25~2). */
export const setZoom = (id: string, scale: number) => invoke<void>('browser_set_zoom', { id, scale });
export const reload = (id: string) => invoke<void>('browser_reload', { id });
export const history = (id: string, dir: -1 | 1) => invoke<void>('browser_history', { id, dir });
export const state = (id: string) => invoke<WebState>('browser_state', { id });
export const close = (id: string) => invoke<void>('browser_close', { id });

export type BrowserInput =
  | { kind: 'click'; x: number; y: number; button: 'left' | 'right'; count: 1 | 2 | 3; mods: string[] }
  | { kind: 'move'; x: number; y: number }
  | { kind: 'drag'; x0: number; y0: number; x1: number; y1: number }
  | { kind: 'scroll'; x: number; y: number; dx: number; dy: number }
  | { kind: 'text'; text: string }
  | { kind: 'key'; chord: string };
export const callScript = (id: string, world: 'page' | 'agent', body: string, args: Record<string, unknown>) => invoke<unknown>('browser_call', { id, world, body, args });
export { callScript as call };
export const input = (id: string, input: BrowserInput) => invoke<void>('browser_input', { id, input });
export const setEmulation = (id: string, o: { width: number | null; height: number | null; mobile: boolean; colorScheme: 'light' | 'dark' | 'system' }) => invoke<void>('browser_set_emulation', { id, ...o });
export const shot = (id: string, region: [number, number, number, number] | null, scale: number | null) => invoke<{ base64: string; width: number; height: number }>('browser_shot', { id, region, scale });
export const gif = (id: string, action: 'start' | 'stop' | 'frame' | 'export' | 'clear', click: [number, number] | null) => invoke<string | null>('browser_gif', { id, action, click });
export const readFiles = (paths: string[], device: string) => invoke<Array<{ name: string; type: string; base64: string }>>('browser_read_files', { paths, device });

// 에이전트 마우스의 상태(spec/02 6.10절). 자리는 페이지의 CSS 픽셀이다. 그리기는 AgentCursor.tsx.
import { createSignal } from 'solid-js';
import { onCut } from './owners';

export interface Cursor {
  x: number;
  y: number;
  /** 누를 때마다 는다. 0이면 아직 누르지 않았다. */
  presses: number;
}

/** 움직이는 시간(ms). */
export const MOVE_MS = 200;
/** 조작이 없으면 걷는 시간(ms). */
const IDLE_MS = 4000;

const cursors = new Map<string, ReturnType<typeof createSignal<Cursor | null>>>();
const timers = new Map<string, ReturnType<typeof setTimeout>>();
/** 지금 화면에 보이는 탭. */
const shown = new Set<string>();

function signal(tabId: string) {
  let value = cursors.get(tabId);
  if (!value) {
    value = createSignal<Cursor | null>(null);
    cursors.set(tabId, value);
  }
  return value;
}

export const cursorOf = (tabId: string): Cursor | null => signal(tabId)[0]();

export function hideCursor(tabId: string): void {
  clearTimeout(timers.get(tabId));
  timers.delete(tabId);
  signal(tabId)[1](null);
}

export function setCursorShown(tabId: string, on: boolean): void {
  if (on) shown.add(tabId);
  else shown.delete(tabId);
}

function put(tabId: string, next: Cursor): void {
  signal(tabId)[1](next);
  clearTimeout(timers.get(tabId));
  timers.set(tabId, setTimeout(() => hideCursor(tabId), IDLE_MS));
}

/** 마우스를 옮긴다. 보이는 탭에서 이미 떠 있던 마우스가 움직이면 도착할 때까지 기다린다. */
export async function moveCursor(tabId: string, x: number, y: number): Promise<void> {
  const from = cursorOf(tabId);
  put(tabId, { x, y, presses: from?.presses ?? 0 });
  if (from && shown.has(tabId) && (from.x !== x || from.y !== y)) await new Promise((resolve) => setTimeout(resolve, MOVE_MS));
}

/** 지금 자리에서 눌렀다. */
export function pressCursor(tabId: string): void {
  const at = cursorOf(tabId);
  if (at) put(tabId, { ...at, presses: at.presses + 1 });
}

onCut(hideCursor);

// 오버레이 띄우기(계획 3.6절): 메뉴·확인 창·알림·팝오버. 그리기는 OverlayHost(host.tsx)이고 공통 틀이 한 번 단다.
// 브라우저 탭 자식 웹뷰는 앱 화면 위에 올라앉아 오버레이가 그 밑으로 들어간다. 그래서 overlayCovers(사각형)가 오버레이가 그 사각형과
// 실제로 겹치는지 알려 준다(계획 4.4절): 확인 창·검색 창은 창 전체를 가리고, 메뉴·팝오버·알림은 자기 사각형만 가린다.
import { createSignal, onCleanup, type Accessor, type JSX } from 'solid-js';
import type { Harness, SessionActivity } from '@agentbridge/ui/protocol';

/** 줄 앞의 하니스 상태 점(세션 고르기). closed면 끝난 세션이다. */
export interface MenuDot {
  harness: Harness;
  activity: SessionActivity;
  closed?: boolean;
}

export type MenuItem =
  | { id: string; label: string; keybinding?: string; checked?: boolean; disabled?: boolean; dot?: MenuDot; children?: MenuItem[] }
  | { separator: true }
  | { header: string };

export interface MenuOptions {
  /** 'right'면 메뉴 오른쪽 끝을 anchor 오른쪽 끝에 맞춘다. */
  align?: 'left' | 'right';
  minWidth?: number;
  /** 열 때 미리 짚을 항목 id. 방향키·Enter가 그 항목부터 움직인다(현재 고른 항목). */
  highlight?: string;
  /** 닫힌 뒤 초점을 돌려보낼 칸. 없으면 뜰 때 초점이 있던 칸(클릭으로 뜨면 그 칸이 안 잡힐 수 있다). */
  returnFocus?: HTMLElement;
  /** 검사 통로 이름(data-probe = overlay.<probe>). 목업 11의 오버레이 이름과 같다. */
  probe?: string;
}

/** 확인 창의 줄. 글자만이거나, 하니스 점·이름·옆에 흐린 설명, 또는 묶음 머리(한 창에 두 묶음을 모을 때). */
export type ConfirmLine = string | { label: string; detail?: string; harness?: Harness } | { header: string };

export interface ConfirmOptions {
  title: string;
  body?: string;
  list?: ConfirmLine[];
  actions: { id: string; label: string; primary?: boolean }[];
  probe?: string;
}

/** 팝오버 틀. 'plain'은 면만 깐다(안쪽 줄 모양은 내용이 정한다). 'tip'은 짧은 설명 글(툴팁)용 여백과 글자 크기. */
export interface PopoverOptions {
  frame?: 'plain' | 'tip';
  /** 'right'면 팝오버 오른쪽 끝을 anchor 오른쪽 끝에 맞춘다. */
  align?: 'left' | 'right';
  probe?: string;
}

export interface ToastOptions {
  kind: 'info' | 'warn' | 'error';
  message: string;
  actions?: { id: string; label: string }[];
}

export interface MenuState {
  anchor: DOMRect;
  items: MenuItem[];
  opts: MenuOptions;
  resolve: (id: string | null) => void;
}
export interface ConfirmState extends ConfirmOptions {
  resolve: (id: string | null) => void;
}
export interface ToastState extends ToastOptions {
  key: number;
  resolve: (id: string | null) => void;
}
export interface PopoverState extends PopoverOptions {
  key: number;
  anchor: DOMRect;
  render: () => JSX.Element;
}

const [menu, setMenu] = createSignal<MenuState | null>(null);
const [dialog, setDialog] = createSignal<ConfirmState | null>(null);
const [toasts, setToasts] = createSignal<ToastState[]>([]);
const [popovers, setPopovers] = createSignal<PopoverState[]>([]);
const [held, setHeld] = createSignal(0);
let nextKey = 1;

// 알림 자리(spec/02 6.1절): 왼쪽 패널이 바닥 줄 위에 자리(dockToasts)를 내면 그 안에 쌓는다 — 브라우저 탭의 웹뷰와 겹치지 않는다.
// 자리가 없으면(패널이 접힘·전체 화면) 창 오른쪽 아래다.
const [toastDock, setToastDock] = createSignal<HTMLElement | null>(null);

export const overlayState = { menu, dialog, toasts, popovers, toastDock };

/** 알림을 쌓을 자리를 낸다. 자리를 낸 컴포넌트 안에서 부르고, 그 컴포넌트가 사라지면 저절로 거둔다. */
export function dockToasts(el: HTMLElement): void {
  setToastDock(el);
  onCleanup(() => setToastDock((cur) => (cur === el ? null : cur)));
}

/** 닫을 때까지 남는 알림인가: 경고·오류와 단추가 있는 알림. 단추 없는 안내 알림만 6초 뒤 사라진다(spec/02 6.1절). */
export function toastStays(o: ToastOptions): boolean {
  return o.kind !== 'info' || !!o.actions?.length;
}

const stayListeners = new Set<() => void>();

/** 닫을 때까지 남는 알림이 새로 뜰 때마다 부른다(셸이 접힌 왼쪽 패널을 편다). 돌려받은 함수로 그만둔다. */
export function onStayingToast(fn: () => void): () => void {
  stayListeners.add(fn);
  return () => stayListeners.delete(fn);
}

export const overlayOpen: Accessor<boolean> = () =>
  menu() !== null || dialog() !== null || popovers().length > 0 || held() > 0;

// ─── 겹침 판정 ───
// 호스트가 메뉴·팝오버·알림의 요소를 알려 주면(trackOverlay) 그 요소의 지금 사각형으로 판정한다. 요소 목록이나 자리가 바뀌면 revision이 올라
// 판정을 읽던 쪽이 다시 읽는다.
const [tracked, setTracked] = createSignal<HTMLElement[]>([]);
const [revision, setRevision] = createSignal(0);
const bump = () => setRevision((n) => n + 1);

/** 오버레이 요소를 겹침 판정에 넣는다. 올려 둔 오버레이 컴포넌트 안에서 자리를 잡은 뒤 부른다. 컴포넌트가 사라지면 저절로 뺀다. */
export function trackOverlay(el: HTMLElement): void {
  onCleanup(trackElement(el));
}

/**
 * 컴포넌트 밖에서 만든 요소(끌기 이름표 · 놓을 자리 표시)를 겹침 판정에 넣는다. 돌려받은 함수로 뺀다. 움직이는 요소도 된다 — 브라우저
 * 탭이 보이는 동안 화면마다 다시 판정한다.
 */
export function trackElement(el: HTMLElement): () => void {
  setTracked((list) => [...list, el]);
  // 자리는 올린 직후 정해지므로(메뉴·팝오버의 place) 한 번 다시 읽게 한다.
  queueMicrotask(bump);
  const observer = typeof ResizeObserver === 'undefined' ? null : new ResizeObserver(bump);
  observer?.observe(el);
  window.addEventListener('resize', bump);
  return () => {
    observer?.disconnect();
    window.removeEventListener('resize', bump);
    setTracked((list) => list.filter((x) => x !== el));
  };
}

export interface Rect {
  x: number;
  y: number;
  width: number;
  height: number;
}

/** 이 사각형(창 안 좌표)을 오버레이가 가리는가. 확인 창·검색 창은 창 전체를 가린다. */
export function overlayCovers(r: Rect): boolean {
  revision();
  if (dialog() !== null || held() > 0) return true;
  return tracked().some((el) => {
    const b = el.getBoundingClientRect();
    return b.left < r.x + r.width && b.right > r.x && b.top < r.y + r.height && b.bottom > r.y;
  });
}

/** 이 파일 밖에서 그리는 오버레이(검색 창 등)가 떠 있는 동안 잡는다. 돌려받은 함수로 놓는다. */
export function holdOverlay(): () => void {
  setHeld((n) => n + 1);
  let released = false;
  return () => {
    if (released) return;
    released = true;
    setHeld((n) => n - 1);
  };
}

/** 메뉴를 띄운다. 고른 항목 id, 닫히면 null. 새 메뉴는 앞 메뉴를 닫는다. */
export function openMenu(anchor: DOMRect, items: MenuItem[], opts: MenuOptions = {}): Promise<string | null> {
  menu()?.resolve(null);
  return new Promise((resolve) => {
    const state: MenuState = {
      anchor,
      items,
      opts,
      resolve: (id) => {
        if (menu() === state) setMenu(null);
        resolve(id);
      },
    };
    setMenu(state);
  });
}

/** 확인 창. 누른 단추 id, Esc는 null. 이미 떠 있는 확인 창은 null로 닫고 바꾼다. */
export function confirm(o: ConfirmOptions): Promise<string | null> {
  dialog()?.resolve(null);
  return new Promise((resolve) => {
    const state: ConfirmState = {
      ...o,
      resolve: (id) => {
        if (dialog() === state) setDialog(null);
        resolve(id);
      },
    };
    setDialog(state);
  });
}

/** 알림. 누른 단추 id, X로 닫거나 저절로 사라지면 null. */
export function toast(o: ToastOptions): Promise<string | null> {
  return new Promise((resolve) => {
    const key = nextKey++;
    const state: ToastState = {
      ...o,
      key,
      resolve: (id) => {
        setToasts((list) => list.filter((x) => x.key !== key));
        resolve(id);
      },
    };
    setToasts((list) => [...list, state]);
    if (toastStays(o)) for (const fn of stayListeners) fn();
  });
}

/** anchor 아래에 render를 띄운다. 돌려받은 함수로 닫는다. 바깥을 누르거나 Esc면 닫힌다. */
export function openPopover(anchor: DOMRect, render: () => JSX.Element, opts: PopoverOptions = {}): () => void {
  const key = nextKey++;
  setPopovers((list) => [...list, { key, anchor, render, frame: opts.frame ?? 'tip', align: opts.align, probe: opts.probe }]);
  return () => setPopovers((list) => list.filter((p) => p.key !== key));
}

export function closePopover(key: number): void {
  setPopovers((list) => list.filter((p) => p.key !== key));
}

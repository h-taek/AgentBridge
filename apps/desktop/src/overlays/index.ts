// 오버레이 띄우기(계획 3.6절): 메뉴·확인 창·알림·팝오버. 그리기는 OverlayHost(host.tsx)이고 공통 틀이 한 번 단다.
// 브라우저 탭 웹뷰는 앱 화면 아래에 있어 오버레이는 그 위에 그대로 그린다. 바깥을 누르면 닫히는 것(overlayOpen)이 떠 있는 동안은
// 앱 화면이 창 전체의 클릭을 받는다(tabs/browser/layer.ts).
// 모두 초점이 있는 창에 뜬다(spec/02 6.1절). 그 창이 닫히면 메인 창이 이어 보인다.
import { createSignal, type JSX } from 'solid-js';
import type { Harness, SessionActivity } from '@ergane/ui/protocol';
import { activeWindowId, shownIn, useWindow, windowIdOf, type WindowId } from '../ui/windows';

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
  /** 아랫줄. */
  detail?: string;
  actions?: { id: string; label: string }[];
  /** 풀리면 닫는다. 기다리는 일이 끝나면 쓸모없는 알림에 준다. */
  until?: Promise<void>;
}

/** 뜬 창. */
interface Placed {
  window: WindowId;
}
export interface MenuState extends Placed {
  anchor: DOMRect;
  items: MenuItem[];
  opts: MenuOptions;
  resolve: (id: string | null) => void;
}
export interface ConfirmState extends ConfirmOptions, Placed {
  resolve: (id: string | null) => void;
}
export interface ToastState extends ToastOptions, Placed {
  key: number;
  resolve: (id: string | null) => void;
}
export interface PopoverState extends PopoverOptions, Placed {
  key: number;
  anchor: DOMRect;
  render: () => JSX.Element;
}

const [menu, setMenu] = createSignal<MenuState | null>(null);
const [dialog, setDialog] = createSignal<ConfirmState | null>(null);
const [toasts, setToasts] = createSignal<ToastState[]>([]);
const [popovers, setPopovers] = createSignal<PopoverState[]>([]);
/** 잡은 창마다 하나씩. */
const [held, setHeld] = createSignal<readonly WindowId[]>([]);
let nextKey = 1;

export const overlayState = { menu, dialog, toasts, popovers };

/** 닫을 때까지 남는 알림인가: 경고·오류와 단추가 있는 알림. 단추 없는 안내 알림만 6초 뒤 사라진다(spec/02 6.1절). */
export function toastStays(o: ToastOptions): boolean {
  return o.kind !== 'info' || !!o.actions?.length;
}


/** 그 창에 바깥을 누르면 닫히는 것이 떠 있는가. */
export const overlayOpen = (id: WindowId): boolean =>
  shownIn(menu(), id) || shownIn(dialog(), id) || popovers().some((p) => shownIn(p, id)) || held().some((x) => shownIn({ window: x }, id));

/** 이 파일 밖에서 그리는 바깥 클릭으로 닫히는 오버레이(검색 창 등)가 떠 있는 동안 잡는다. 그 컴포넌트가 놓인 창에 건다. 돌려받은 함수로 놓는다. */
export function holdOverlay(): () => void {
  const id = windowIdOf(useWindow()());
  setHeld((list) => [...list, id]);
  let released = false;
  return () => {
    if (released) return;
    released = true;
    setHeld((list) => list.filter((_, i) => i !== list.indexOf(id)));
  };
}

/** 메뉴를 띄운다. 고른 항목 id, 닫히면 null. 새 메뉴는 앞 메뉴를 닫는다. */
export function openMenu(anchor: DOMRect, items: MenuItem[], opts: MenuOptions = {}): Promise<string | null> {
  menu()?.resolve(null);
  return new Promise((resolve) => {
    const state: MenuState = {
      window: activeWindowId(),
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
      window: activeWindowId(),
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
      window: activeWindowId(),
      key,
      resolve: (id) => {
        setToasts((list) => list.filter((x) => x.key !== key));
        resolve(id);
      },
    };
    setToasts((list) => [...list, state]);
    void o.until?.then(() => state.resolve(null));
  });
}

/** anchor 아래에 render를 띄운다. 돌려받은 함수로 닫는다. 바깥을 누르거나 Esc면 닫힌다. */
export function openPopover(anchor: DOMRect, render: () => JSX.Element, opts: PopoverOptions = {}): () => void {
  const key = nextKey++;
  setPopovers((list) => [...list, { key, window: activeWindowId(), anchor, render, frame: opts.frame ?? 'tip', align: opts.align, probe: opts.probe }]);
  return () => setPopovers((list) => list.filter((p) => p.key !== key));
}

export function closePopover(key: number): void {
  setPopovers((list) => list.filter((p) => p.key !== key));
}

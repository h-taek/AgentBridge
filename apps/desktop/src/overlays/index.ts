// 오버레이 띄우기(계획 3.6절): 메뉴·확인 창·알림·팝오버. 그리기는 OverlayHost(host.tsx)이고 공통 틀이 한 번 단다.
// 오버레이가 하나라도 떠 있으면 overlayOpen이 참이다(브라우저 탭 자식 웹뷰가 이것을 보고 사진으로 바꾼다, 계획 4.4절).
// 알림은 창 구석에 쌓이고 자식 웹뷰와 겹치는 판정에 넣지 않는다.
import { createSignal, type Accessor, type JSX } from 'solid-js';
import type { Harness } from '@agentbridge/ui/protocol';

export type MenuItem =
  | { id: string; label: string; keybinding?: string; checked?: boolean; disabled?: boolean; children?: MenuItem[] }
  | { separator: true }
  | { header: string };

export interface MenuOptions {
  /** 'right'면 메뉴 오른쪽 끝을 anchor 오른쪽 끝에 맞춘다. */
  align?: 'left' | 'right';
  minWidth?: number;
}

/** 확인 창의 줄. 글자만이거나, 하니스 점·이름·옆에 흐린 설명, 또는 묶음 머리(한 창에 두 묶음을 모을 때). */
export type ConfirmLine = string | { label: string; detail?: string; harness?: Harness } | { header: string };

export interface ConfirmOptions {
  title: string;
  body?: string;
  list?: ConfirmLine[];
  actions: { id: string; label: string; primary?: boolean }[];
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
export interface PopoverState {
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

export const overlayState = { menu, dialog, toasts, popovers };

export const overlayOpen: Accessor<boolean> = () =>
  menu() !== null || dialog() !== null || popovers().length > 0 || held() > 0;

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
  });
}

/** anchor 아래에 render를 띄운다. 돌려받은 함수로 닫는다. 바깥을 누르거나 Esc면 닫힌다. */
export function openPopover(anchor: DOMRect, render: () => JSX.Element): () => void {
  const key = nextKey++;
  setPopovers((list) => [...list, { key, anchor, render }]);
  return () => setPopovers((list) => list.filter((p) => p.key !== key));
}

export function closePopover(key: number): void {
  setPopovers((list) => list.filter((p) => p.key !== key));
}

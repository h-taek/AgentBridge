// 오버레이를 그린다(목업 11의 .mn·.dlg·.tst). 공통 틀이 한 번 단다. 면은 rgba(30,30,30,.6)에 흐림 12px(spec/02 6.1절).
import { For, Show, createSignal, onCleanup, onMount, untrack, type JSX } from 'solid-js';
import { Portal } from 'solid-js/web';
import { Chevron } from '../ui/chevron';
import { StatusDot } from '../ui/dot';
import { Icon } from '../ui/icons';
import { t } from '../i18n';
import {
  closePopover,
  overlayState,
  toastStays,
  trackOverlay,
  type ConfirmState,
  type MenuItem,
  type MenuState,
  type PopoverState,
  type ToastState,
} from '.';
import './overlays.css';

const MARGIN = 8;
/** 단추 없는 정보 알림은 이만큼 뒤 저절로 닫힌다. 경고·오류와 단추가 있는 알림은 닫을 때까지 남는다. */
export const INFO_TOAST_MS = 6000;

type Entry = Extract<MenuItem, { id: string }>;
const isEntry = (i: MenuItem): i is Entry => 'id' in i;

/** 창 밖으로 나가지 않게 left·top을 고친다. */
function place(el: HTMLElement, left: number, top: number, flipTop?: number): void {
  const w = el.offsetWidth;
  const h = el.offsetHeight;
  const vw = window.innerWidth;
  const vh = window.innerHeight;
  let x = Math.min(left, vw - w - MARGIN);
  let y = top;
  if (y + h > vh - MARGIN) y = flipTop !== undefined ? flipTop - h : vh - h - MARGIN;
  x = Math.max(MARGIN, x);
  y = Math.max(MARGIN, y);
  el.style.left = `${x}px`;
  el.style.top = `${y}px`;
}

function MenuList(props: {
  items: MenuItem[];
  anchor: DOMRect;
  opts: MenuState['opts'];
  context: boolean;
  probe?: string;
  highlight?: string;
  submenu?: boolean;
  onPick: (id: string) => void;
  onClose: () => void;
  active: boolean;
}) {
  let el!: HTMLDivElement;
  const entries = () => props.items.filter(isEntry).filter((i) => !i.disabled);
  // 여는 순간의 고른 항목만 짚는다(이후 바뀌는 값은 무시한다).
  const [hi, setHi] = createSignal<string | null>(untrack(() => props.highlight ?? null));
  const [sub, setSub] = createSignal<{ item: Entry; rect: DOMRect } | null>(null);
  const checks = () => props.items.some((i) => isEntry(i) && i.checked !== undefined);

  onMount(() => {
    // 맨 위 메뉴로 초점을 옮겨 키가 뒤 화면(터미널 등)으로 새지 않게 한다.
    el.focus({ preventScroll: true });
    if (props.opts.minWidth) el.style.minWidth = `${props.opts.minWidth}px`;
    const a = props.anchor;
    if (props.submenu) place(el, a.right + 2, a.top - 4, a.bottom + 4);
    else {
      const top = a.height > 0 ? a.bottom + 4 : a.bottom;
      const left = props.opts.align === 'right' ? a.right - el.offsetWidth : a.left;
      place(el, left, top, a.height > 0 ? a.top - 4 : a.top);
    }
    trackOverlay(el);
  });

  const openSub = (item: Entry, target: HTMLElement) => {
    if (item.children?.length) setSub({ item, rect: target.getBoundingClientRect() });
    else setSub(null);
  };
  const choose = (item: Entry, target: HTMLElement) => {
    if (item.disabled) return;
    if (item.children?.length) openSub(item, target);
    else props.onPick(item.id);
  };

  const onKey = (e: KeyboardEvent) => {
    if (!props.active || sub()) return;
    const list = entries();
    const i = list.findIndex((x) => x.id === hi());
    if (['ArrowDown', 'ArrowUp', 'ArrowLeft', 'ArrowRight', 'Enter', ' ', 'Tab'].includes(e.key)) e.stopPropagation();
    if (e.key === 'Tab') {
      e.preventDefault();
    } else if (e.key === 'ArrowDown' || e.key === 'ArrowUp') {
      e.preventDefault();
      const step = e.key === 'ArrowDown' ? 1 : -1;
      const next = list[(i + step + list.length) % list.length] ?? list[0];
      setHi(next?.id ?? null);
    } else if (e.key === 'Enter' || (e.key === 'ArrowRight' && list[i]?.children)) {
      e.preventDefault();
      if (i >= 0) choose(list[i], el.querySelector<HTMLElement>(`[data-id="${CSS.escape(list[i].id)}"]`)!);
    } else if (e.key === 'ArrowLeft' && props.submenu) {
      e.preventDefault();
      props.onClose();
    }
  };
  window.addEventListener('keydown', onKey, true);
  onCleanup(() => window.removeEventListener('keydown', onKey, true));

  return (
    <>
      <div
        ref={el}
        class="ov mn"
        classList={{ rc: props.context }}
        role="menu"
        tabindex={-1}
        data-probe={props.submenu ? 'overlay.submenu' : (props.probe ?? 'overlay.menu')}
      >
        <For each={props.items}>
          {(item) =>
            'separator' in item ? (
              <div class="sep" role="separator" />
            ) : 'header' in item ? (
              <div class="hd" classList={{ ckp: checks() }}>
                {item.header}
              </div>
            ) : (
              <div
                class="it"
                role="menuitem"
                data-id={item.id}
                aria-disabled={item.disabled}
                classList={{ hi: hi() === item.id, off: !!item.disabled }}
                onMouseEnter={(e) => {
                  setHi(item.disabled ? null : item.id);
                  openSub(item, e.currentTarget);
                }}
                onClick={(e) => choose(item, e.currentTarget)}
              >
                <Show when={checks()}>
                  <span class="ck">
                    <Show when={item.checked}>
                      <Icon name="check" size={14} />
                    </Show>
                  </span>
                </Show>
                <Show when={item.dot}>
                  {(d) => <StatusDot harness={d().harness} activity={d().activity} closed={d().closed} size={15} />}
                </Show>
                <span class="lb">{item.label}</span>
                <Show when={item.keybinding}>
                  <span class="k">{item.keybinding}</span>
                </Show>
                <Show when={item.children?.length}>
                  <span class="k">
                    <Chevron dir="right" kind="dropdown" />
                  </span>
                </Show>
              </div>
            )
          }
        </For>
      </div>
      <Show when={sub()} keyed>
        {(s) => (
          <MenuList
            items={s.item.children!}
            anchor={s.rect}
            opts={{}}
            context={false}
            submenu
            active
            onPick={props.onPick}
            onClose={() => setSub(null)}
          />
        )}
      </Show>
    </>
  );
}

/** 오버레이가 뜰 때의 초점. 닫히면 그리로 돌려보낸다(to가 있으면 그 칸, 없으면 뜰 때 초점이 있던 칸). */
function rememberFocus(to?: HTMLElement): void {
  const prev = to ?? (document.activeElement as HTMLElement | null);
  onCleanup(() => {
    if (prev?.isConnected && prev !== document.body) prev.focus({ preventScroll: true });
  });
}

function MenuLayer(props: { state: MenuState }) {
  rememberFocus(untrack(() => props.state.opts.returnFocus));
  const onKey = (e: KeyboardEvent) => {
    if (e.key === 'Escape') {
      e.preventDefault();
      e.stopPropagation();
      props.state.resolve(null);
    }
  };
  const onDown = (e: MouseEvent) => {
    if (!(e.target as Element).closest?.('.mn')) props.state.resolve(null);
  };
  // 창이 초점을 잃으면(다른 앱으로) 닫는다.
  const onBlur = () => props.state.resolve(null);
  window.addEventListener('keydown', onKey, true);
  window.addEventListener('mousedown', onDown, true);
  window.addEventListener('blur', onBlur);
  onCleanup(() => {
    window.removeEventListener('keydown', onKey, true);
    window.removeEventListener('mousedown', onDown, true);
    window.removeEventListener('blur', onBlur);
  });
  return (
    <MenuList
      items={props.state.items}
      anchor={props.state.anchor}
      opts={props.state.opts}
      context={props.state.anchor.width === 0 && props.state.anchor.height === 0}
      probe={props.state.opts.probe}
      highlight={props.state.opts.highlight}
      active
      onPick={(id) => props.state.resolve(id)}
      onClose={() => props.state.resolve(null)}
    />
  );
}

function ConfirmLayer(props: { state: ConfirmState }) {
  let box!: HTMLDivElement;
  rememberFocus();
  const primary = () => props.state.actions.find((a) => a.primary);
  const onKey = (e: KeyboardEvent) => {
    if (e.key === 'Escape') {
      e.preventDefault();
      e.stopPropagation();
      props.state.resolve(null);
    } else if (e.key === 'Enter') {
      e.stopPropagation();
      if (primary() && !(e.target instanceof HTMLButtonElement && box.contains(e.target))) {
        e.preventDefault();
        props.state.resolve(primary()!.id);
      }
    } else if (e.key === 'Tab') {
      // Tab 초점을 확인 창 단추 안에 가둔다.
      e.preventDefault();
      e.stopPropagation();
      const buttons = [...box.querySelectorAll<HTMLButtonElement>('button')];
      if (buttons.length === 0) return;
      const i = buttons.indexOf(document.activeElement as HTMLButtonElement);
      const next = e.shiftKey ? (i <= 0 ? buttons.length - 1 : i - 1) : (i + 1) % buttons.length;
      buttons[next].focus();
    } else if (!box.contains(e.target as Node)) {
      // 창 밖(뒤 화면)으로 가는 키는 막는다.
      e.stopPropagation();
    }
  };
  window.addEventListener('keydown', onKey, true);
  onCleanup(() => window.removeEventListener('keydown', onKey, true));
  // 가운데 위쪽(창 높이 32% 자리에 가운데를 둔다, 목업 11 modal). 창 높이 안에 들게 한다(넘으면 목록만 스크롤).
  // 떠 있는 동안 창 크기가 바뀌면 다시 잰다.
  const place = () => {
    box.style.maxHeight = `${window.innerHeight - MARGIN * 2}px`;
    const h = box.offsetHeight;
    box.style.top = `${Math.max(MARGIN, Math.min(window.innerHeight * 0.32 - h / 2, window.innerHeight - h - MARGIN))}px`;
  };
  window.addEventListener('resize', place);
  onCleanup(() => window.removeEventListener('resize', place));
  onMount(() => {
    place();
    (box.querySelector<HTMLButtonElement>('button.pri') ?? box.querySelector<HTMLButtonElement>('button'))?.focus();
  });
  return (
    <>
      <div class="scr" data-probe="overlay.scrim" />
      <div ref={box} class="ov dlg" role="alertdialog" aria-modal="true" tabindex={-1} data-probe={props.state.probe ?? 'overlay.confirm'}>
        <h4>{props.state.title}</h4>
        <Show when={props.state.body}>
          <p>{props.state.body}</p>
        </Show>
        <Show when={props.state.list?.length}>
          <ul>
            <For each={props.state.list}>
              {(line) =>
                typeof line === 'string' ? (
                  <li>{line}</li>
                ) : 'header' in line ? (
                  <li class="hd">{line.header}</li>
                ) : (
                  <li>
                    <Show when={line.harness}>
                      <StatusDot harness={line.harness!} activity="running" size={14} />
                    </Show>
                    <span>{line.label}</span>
                    <Show when={line.detail}>
                      <span class="dt">· {line.detail}</span>
                    </Show>
                  </li>
                )
              }
            </For>
          </ul>
        </Show>
        <div class="bt">
          <For each={props.state.actions}>
            {(a) => (
              <button type="button" class="btn2" classList={{ pri: !!a.primary }} onClick={() => props.state.resolve(a.id)}>
                {a.label}
              </button>
            )}
          </For>
        </div>
      </div>
    </>
  );
}

function ToastView(props: { state: ToastState }) {
  let el!: HTMLDivElement;
  let msg!: HTMLDivElement;
  // 글은 3줄까지(spec/02 6.1절). 넘치면 꺾쇠를 보이고, 펼치면 다 보인다(접을 수 있게 꺾쇠는 남는다).
  const [open, setOpen] = createSignal(false);
  const [long, setLong] = createSignal(false);
  onMount(() => {
    trackOverlay(el);
    const measure = () => setLong(open() || msg.scrollHeight > msg.clientHeight + 1);
    measure();
    if (typeof ResizeObserver !== 'undefined') {
      const ro = new ResizeObserver(measure);
      ro.observe(msg);
      onCleanup(() => ro.disconnect());
    }
  });
  if (untrack(() => !toastStays(props.state))) {
    const timer = setTimeout(() => props.state.resolve(null), INFO_TOAST_MS);
    onCleanup(() => clearTimeout(timer));
  }
  return (
    <div ref={el} class="ov tst" role={props.state.kind === 'info' ? 'status' : 'alert'} data-kind={props.state.kind} data-probe="overlay.toast">
      <Icon name={props.state.kind === 'info' ? 'info' : 'warn'} size={16} />
      <div class="tx">
        <div ref={msg} class="msg" classList={{ open: open() }}>
          {props.state.message}
        </div>
        <Show when={props.state.actions?.length}>
          <div class="acts">
            <For each={props.state.actions}>
              {(a) => (
                <button type="button" class="btn2" onClick={() => props.state.resolve(a.id)}>
                  {a.label}
                </button>
              )}
            </For>
          </div>
        </Show>
      </div>
      <div class="btns">
        <button type="button" class="x" aria-label={t('shell.common.close')} onClick={() => props.state.resolve(null)}>
          <Icon name="x" size={14} />
        </button>
        <Show when={long()}>
          <button
            type="button"
            class="x"
            aria-label={t(open() ? 'shell.common.collapse' : 'shell.common.expand')}
            aria-expanded={open()}
            data-probe="overlay.toast.more"
            onClick={() => setOpen((v) => !v)}
          >
            <Chevron dir={open() ? 'up' : 'down'} kind="toggle" />
          </button>
        </Show>
      </div>
    </div>
  );
}

function PopoverView(props: { state: PopoverState }) {
  let el!: HTMLDivElement;
  const reposition = () => {
    const a = props.state.anchor;
    const left = props.state.align === 'right' ? a.right - el.offsetWidth : a.left;
    place(el, left, a.bottom + 4, a.top - 4);
  };
  onMount(() => {
    reposition();
    trackOverlay(el);
    // 내용이 늦게 와 커지면(브랜치 목록 등) 창 밖으로 밀려나지 않게 자리를 다시 잡는다.
    if (typeof ResizeObserver === 'undefined') return;
    const observer = new ResizeObserver(reposition);
    observer.observe(el);
    onCleanup(() => observer.disconnect());
  });
  const onDown = (e: MouseEvent) => {
    if (!el.contains(e.target as Node)) closePopover(props.state.key);
  };
  const onKey = (e: KeyboardEvent) => {
    if (e.key === 'Escape') closePopover(props.state.key);
  };
  window.addEventListener('mousedown', onDown, true);
  window.addEventListener('keydown', onKey, true);
  onCleanup(() => {
    window.removeEventListener('mousedown', onDown, true);
    window.removeEventListener('keydown', onKey, true);
  });
  return (
    <div
      ref={el}
      class="ov"
      classList={{ pop: props.state.frame !== 'plain' }}
      data-probe={props.state.probe ?? 'overlay.popover'}
    >
      {props.state.render()}
    </div>
  );
}

export function OverlayHost(): JSX.Element {
  const { menu, dialog, toasts, popovers, toastDock } = overlayState;
  return (
    <div class="overlays">
      <For each={popovers()}>{(p) => <PopoverView state={p} />}</For>
      <Show when={menu()} keyed>
        {(m) => <MenuLayer state={m} />}
      </Show>
      <Show when={dialog()} keyed>
        {(d) => <ConfirmLayer state={d} />}
      </Show>
      <Show
        when={toastDock()}
        keyed
        fallback={
          <div class="tsts" data-probe="overlay.toasts">
            <For each={toasts()}>{(x) => <ToastView state={x} />}</For>
          </div>
        }
      >
        {(dock) => (
          <Portal mount={dock}>
            <div class="tsts docked" data-probe="overlay.toasts">
              <For each={toasts()}>{(x) => <ToastView state={x} />}</For>
            </div>
          </Portal>
        )}
      </Show>
    </div>
  );
}

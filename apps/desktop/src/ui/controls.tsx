// 공통 조작 부품: 전환 단추(Segmented), 켜기(Toggle), 고르기 칸(Select), 32px 머리 줄(HeadRow), 줄 목록(LineList).
// 생김새는 목업 07(.cseg·.ln2), 09(.tgl·.sel), 10(.dh)이다. 포인트 색 없이 흰색-검정 명도로만 나타낸다.
import { For, Show, createSignal, type JSX } from 'solid-js';
import { openMenu } from '../overlays';
import { Chevron } from './chevron';
import './ui.css';

export interface SegmentedOption<T extends string> {
  value: T;
  label: string;
  /** 옆에 흐리게 붙는 수 등. */
  extra?: string;
}

/** 전환 단추: 알약 안에서 하나를 고른다(목업 07 '요약 | 대화 | 스냅샷'). */
export function Segmented<T extends string>(props: {
  options: SegmentedOption<T>[];
  value: T;
  onChange: (v: T) => void;
  class?: string;
}) {
  return (
    <div class={`ui-seg ${props.class ?? ''}`} role="tablist">
      <For each={props.options}>
        {(o) => (
          <button
            type="button"
            role="tab"
            aria-selected={o.value === props.value}
            classList={{ on: o.value === props.value }}
            onClick={() => props.onChange(o.value)}
          >
            {o.label}
            <Show when={o.extra}>
              <em>{o.extra}</em>
            </Show>
          </button>
        )}
      </For>
    </div>
  );
}

/** 켜기(목업 09 .tgl). */
export function Toggle(props: { checked: boolean; onChange: (v: boolean) => void; disabled?: boolean; label?: string }) {
  return (
    <button
      type="button"
      role="switch"
      aria-checked={props.checked}
      aria-label={props.label}
      class="ui-tgl"
      classList={{ on: props.checked }}
      disabled={props.disabled}
      onClick={() => props.onChange(!props.checked)}
    >
      <i />
    </button>
  );
}

export interface SelectOption<T extends string> {
  value: T;
  label: string;
}

/** 고르기 칸(목업 09 .sel). 누르면 고른 값에 체크가 붙은 메뉴가 칸 오른쪽에 맞춰 뜬다. */
export function Select<T extends string>(props: {
  options: SelectOption<T>[];
  value: T;
  onChange: (v: T) => void;
  disabled?: boolean;
}) {
  let el!: HTMLButtonElement;
  const label = () => props.options.find((o) => o.value === props.value)?.label ?? '';
  const open = async () => {
    const picked = await openMenu(
      el.getBoundingClientRect(),
      props.options.map((o) => ({ id: o.value, label: o.label, checked: o.value === props.value })),
      { align: 'right', minWidth: el.getBoundingClientRect().width, probe: 'overlay.select' },
    );
    if (picked !== null && picked !== props.value) props.onChange(picked as T);
  };
  return (
    <button type="button" ref={el} class="ui-sel" disabled={props.disabled} onClick={() => void open()}>
      <span>{label()}</span>
      <Chevron dir="down" kind="dropdown" />
    </button>
  );
}

/** 탭 안 머리 줄(편집기·diff·모바일): 32px 투명 바탕(spec/02 6.3절, 목업 10 .dh). */
export function HeadRow(props: { children: JSX.Element; class?: string }) {
  return <div class={`ui-head ${props.class ?? ''}`}>{props.children}</div>;
}

export interface LineItem {
  id: string;
  /** 줄 머리(32px). */
  head: JSX.Element;
  /** 펼치면 보일 내용. 없으면 펼치지 않는다. */
  body?: () => JSX.Element;
}

/** 줄 목록(목업 07 .ln2): 32px 줄을 누르면 그 아래가 펼쳐진다. 여닫는 꺾쇠는 18px. */
export function LineList(props: { items: LineItem[]; onOpen?: (id: string) => void }) {
  const [open, setOpen] = createSignal<ReadonlySet<string>>(new Set());
  const toggle = (id: string) => {
    const next = new Set(open());
    if (next.has(id)) next.delete(id);
    else next.add(id);
    setOpen(next);
    props.onOpen?.(id);
  };
  return (
    <div class="ui-lines">
      <For each={props.items}>
        {(item) => (
          <div class="ln" classList={{ open: open().has(item.id) }}>
            <button type="button" class="l" onClick={() => toggle(item.id)}>
              <Show when={item.body} fallback={<span class="cv-sp" />}>
                <Chevron dir={open().has(item.id) ? 'down' : 'right'} kind="toggle" />
              </Show>
              {item.head}
            </button>
            <Show when={item.body && open().has(item.id)}>
              <div class="d">{item.body!()}</div>
            </Show>
          </div>
        )}
      </For>
    </div>
  );
}

/** 오른쪽 패널 안 묶음 머리(목업 01 .rsec): 26px, 13px, 여닫는 꺾쇠 18px. 파일 뿌리·Git 묶음 머리가 쓴다. */
export function PanelSection(props: { open: boolean; onToggle: () => void; children: JSX.Element; meta?: string }) {
  return (
    <button type="button" class="ui-rsec" data-probe="shell.right.section" onClick={() => props.onToggle()}>
      <Chevron dir={props.open ? 'down' : 'right'} kind="toggle" />
      {props.children}
      <Show when={props.meta}>
        <span class="meta">{props.meta}</span>
      </Show>
    </button>
  );
}

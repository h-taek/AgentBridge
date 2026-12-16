// 가운데 탭 영역(spec/02 6.1절, 목업 01 .stage). 분할은 두 층이다.
// - 워크스페이스 사이: 나란히 띄운 둘만 떨어진 카드(테두리·틈·꼬리)로, 하나면 내용이 판 전체를 채운다.
// - 워크스페이스 안: VS Code 편집기 그룹처럼 칸마다 납작한 탭 줄.
// 모든 워크스페이스의 탭은 늘 마운트해 두고 가린다(세션 프로세스·터미널이 탭 전환에 끊기지 않는다, spec/02 2.1절).
import { For, Index, Show, createMemo, createSignal } from 'solid-js';
import { Dynamic } from 'solid-js/web';
import { t } from '../i18n';
import { openMenu } from '../overlays';
import { sessionIdOf, visibleWorkspaces } from '../state/actions';
import type { Layout, Tab, WorkspaceView } from '../state/model';
import { dropTab, focusGroup, focusTab, moveTab, resizeLayout, setSideBySide, splitGroup, state } from '../state/store';
import { getTabKind } from '../tabs/registry';
import { StatusDot } from '../ui/dot';
import { Icon } from '../ui/icons';
import { requestCloseTabs } from './actions';

const DRAG_TYPE = 'application/x-agentbridge-tab';

export function Stage() {
  const visible = createMemo(() => (state.center === 'tabs' ? visibleWorkspaces(state) : []));
  const two = () => visible().length === 2;
  return (
    <div class="stage" classList={{ two: two() }} data-probe="shell.stage">
      <For each={state.workspaces}>
        {(w) => <Card w={w} shown={visible().includes(w.path)} framed={two()} />}
      </For>
    </div>
  );
}

function Card(props: { w: WorkspaceView; shown: boolean; framed: boolean }) {
  const focus = () => state.focusPath === props.w.path;
  return (
    <section
      class="card"
      classList={{ framed: props.framed, focus: props.framed && focus() }}
      hidden={!props.shown}
      data-probe="shell.card"
      data-workspace={props.w.path}
    >
      <Show when={props.framed}>
        <button
          type="button"
          class="ctag"
          title={t('shell.tabbar.removeFromSplit')}
          onClick={() => setSideBySide(props.w.path, null)}
        >
          <Icon name="x" size={13} />
        </button>
      </Show>
      <div class="groups">
        <LayoutView w={props.w} node={props.w.layout} at={[]} shown={props.shown} />
      </div>
    </section>
  );
}

function LayoutView(props: { w: WorkspaceView; node: Layout; at: number[]; shown: boolean }) {
  const leaf = () => ('group' in props.node ? props.node.group : null);
  return (
    <Show when={leaf()} keyed fallback={<SplitView w={props.w} node={props.node as Extract<Layout, { dir: string }>} at={props.at} shown={props.shown} />}>
      {(gid) => <GroupView w={props.w} gid={gid} shown={props.shown} />}
    </Show>
  );
}

function SplitView(props: { w: WorkspaceView; node: Extract<Layout, { dir: string }>; at: number[]; shown: boolean }) {
  let box!: HTMLDivElement;
  const startDrag = (i: number, e: MouseEvent) => {
    e.preventDefault();
    const row = props.node.dir === 'row';
    const total = row ? box.clientWidth : box.clientHeight;
    const start = row ? e.clientX : e.clientY;
    const sizes = [...props.node.sizes];
    const sum = sizes[i - 1] + sizes[i];
    const move = (ev: MouseEvent) => {
      const delta = ((row ? ev.clientX : ev.clientY) - start) / total;
      const a = Math.min(sum - 0.08, Math.max(0.08, sizes[i - 1] + delta));
      const next = [...sizes];
      next[i - 1] = a;
      next[i] = sum - a;
      resizeLayout(props.w.path, props.at, next);
    };
    const up = () => {
      window.removeEventListener('mousemove', move);
      window.removeEventListener('mouseup', up);
    };
    window.addEventListener('mousemove', move);
    window.addEventListener('mouseup', up);
  };
  return (
    <div ref={box} class="split" classList={{ column: props.node.dir === 'column' }}>
      <Index each={props.node.children}>
        {(child, i) => (
          <>
            <Show when={i > 0}>
              <div class="gl" onMouseDown={(e) => startDrag(i, e)} />
            </Show>
            <div class="cell" style={{ 'flex-grow': props.node.sizes[i] }}>
              <LayoutView w={props.w} node={child()} at={[...props.at, i]} shown={props.shown} />
            </div>
          </>
        )}
      </Index>
    </div>
  );
}

function hasTab(e: DragEvent): boolean {
  return !!e.dataTransfer?.types.includes(DRAG_TYPE);
}

function GroupView(props: { w: WorkspaceView; gid: string; shown: boolean }) {
  const g = () => props.w.groups[props.gid];
  const isFocus = () => state.focusPath === props.w.path && props.w.focusGroupId === props.gid;
  const [zone, setZone] = createSignal<'center' | 'right' | 'down' | null>(null);
  const [before, setBefore] = createSignal<number | null>(null);
  let strip!: HTMLDivElement;

  const stripIndex = (e: DragEvent): number => {
    const heads = [...strip.querySelectorAll<HTMLElement>('.tab')];
    const i = heads.findIndex((h) => {
      const r = h.getBoundingClientRect();
      return e.clientX < r.left + r.width / 2;
    });
    return i < 0 ? heads.length : i;
  };
  const zoneOf = (e: DragEvent, el: HTMLElement): 'center' | 'right' | 'down' => {
    const r = el.getBoundingClientRect();
    if (e.clientX > r.left + r.width * 0.7) return 'right';
    if (e.clientY > r.top + r.height * 0.7) return 'down';
    return 'center';
  };

  return (
    <div
      class="group"
      classList={{ focus: isFocus() }}
      data-group={props.gid}
      onMouseDown={() => {
        const active = g()?.activeTabId;
        if (active) focusTab(active);
        else focusGroup(props.w.path, props.gid);
      }}
    >
      <div
        ref={strip}
        class="tabs"
        data-probe="card.tabs"
        onDragOver={(e) => {
          if (!hasTab(e)) return;
          e.preventDefault();
          setBefore(stripIndex(e));
        }}
        onDragLeave={() => setBefore(null)}
        onDrop={(e) => {
          const id = e.dataTransfer?.getData(DRAG_TYPE);
          setBefore(null);
          if (!id) return;
          e.preventDefault();
          moveTab(id, props.gid, stripIndex(e));
        }}
      >
        <For each={g()?.tabs ?? []}>
          {(tab, i) => (
            <TabHead
              w={props.w}
              gid={props.gid}
              tab={tab}
              active={g()?.activeTabId === tab.id}
              dropBefore={before() === i()}
            />
          )}
        </For>
      </div>
      <div
        class="views"
        onDragOver={(e) => {
          if (!hasTab(e)) return;
          e.preventDefault();
          setZone(zoneOf(e, e.currentTarget));
        }}
        onDragLeave={() => setZone(null)}
        onDrop={(e) => {
          const id = e.dataTransfer?.getData(DRAG_TYPE);
          const z = zoneOf(e, e.currentTarget);
          setZone(null);
          if (!id) return;
          e.preventDefault();
          dropTab(id, props.gid, z);
        }}
      >
        <For each={g()?.tabs ?? []}>
          {(tab) => {
            const visible = () => props.shown && g()?.activeTabId === tab.id;
            return (
              <div class="view" hidden={g()?.activeTabId !== tab.id}>
                <TabBody tab={tab} visible={visible()} focused={visible() && isFocus()} />
              </div>
            );
          }}
        </For>
        <Show when={zone()}>
          <div
            class="drop-zone"
            style={
              zone() === 'right'
                ? { top: '0', bottom: '0', right: '0', width: '50%' }
                : zone() === 'down'
                  ? { left: '0', right: '0', bottom: '0', height: '50%' }
                  : { inset: '0' }
            }
          />
        </Show>
      </div>
    </div>
  );
}

function TabIcon(props: { tab: Tab }) {
  const session = () => {
    const id = sessionIdOf(props.tab);
    if (id === null) return undefined;
    return Object.values(state.sessions)
      .flat()
      .find((s) => s.sessionId === id);
  };
  return (
    <Show when={session()?.model} fallback={<Icon name={getTabKind(props.tab.kind)?.icon ?? 'file'} size={14} />}>
      <StatusDot harness={session()!.model!} activity={session()!.activity} closed={session()!.closedAt !== null} size={14} />
    </Show>
  );
}

function TabHead(props: { w: WorkspaceView; gid: string; tab: Tab; active: boolean; dropBefore: boolean }) {
  const title = () => getTabKind(props.tab.kind)?.title(props.tab as never) ?? props.tab.title;
  const onContext = async (e: MouseEvent) => {
    e.preventDefault();
    const tabs = props.w.groups[props.gid].tabs;
    const i = tabs.findIndex((x) => x.id === props.tab.id);
    const picked = await openMenu(new DOMRect(e.clientX, e.clientY, 0, 0), [
      { id: 'close', label: t('shell.menu.close'), keybinding: '⌘W' },
      { id: 'others', label: t('shell.menu.closeOthers'), disabled: tabs.length < 2 },
      { id: 'right', label: t('shell.menu.closeRight'), disabled: i === tabs.length - 1 },
      { separator: true },
      { id: 'split-right', label: t('shell.menu.splitRight') },
      { id: 'split-down', label: t('shell.menu.splitDown') },
    ]);
    const ids = tabs.map((x) => x.id);
    switch (picked) {
      case 'close':
        return void requestCloseTabs([props.tab.id]);
      case 'others':
        return void requestCloseTabs(ids.filter((id) => id !== props.tab.id));
      case 'right':
        return void requestCloseTabs(ids.slice(i + 1));
      case 'split-right':
        return splitGroup(props.gid, 'row', props.tab.id);
      case 'split-down':
        return splitGroup(props.gid, 'column', props.tab.id);
    }
  };
  return (
    <div
      class="tab"
      classList={{ on: props.active, 'drop-before': props.dropBefore }}
      role="tab"
      aria-selected={props.active}
      draggable={true}
      data-probe="card.tab"
      data-tab={props.tab.id}
      onClick={() => focusTab(props.tab.id)}
      onContextMenu={(e) => void onContext(e)}
      onDragStart={(e) => {
        e.dataTransfer?.setData(DRAG_TYPE, props.tab.id);
        if (e.dataTransfer) e.dataTransfer.effectAllowed = 'move';
      }}
    >
      <TabIcon tab={props.tab} />
      {title()}
    </div>
  );
}

function TabBody(props: { tab: Tab; visible: boolean; focused: boolean }) {
  const kind = () => getTabKind(props.tab.kind);
  return (
    <Show when={kind()} fallback={<div class="vbody">{props.tab.title}</div>}>
      {(k) => <Dynamic component={k().Body} tab={props.tab as never} visible={props.visible} focused={props.focused} />}
    </Show>
  );
}

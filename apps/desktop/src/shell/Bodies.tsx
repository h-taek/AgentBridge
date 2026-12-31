// 열린 탭의 몸체. 카드·그룹 안에 그리지 않고 탭 id마다 한 번만 만들어, 그 탭이 있는 창의 몸체 층(area.tsx)에 놓고 자기 그룹 자리의
// 사각형을 따라 위치만 옮긴다. 그래서 다른 워크스페이스를 닫거나, 그룹을 나누거나, 탭을 다른 그룹이나 다른 창으로 옮겨도 몸체가 다시
// 마운트되지 않는다(세션 탭 몸체는 onCleanup에서 detach한다, spec/02 2.1절). DOM 요소가 옮겨지는 것은 창이 바뀔 때뿐이다
// (iframe은 옮기면 다시 불러온다). 모든 탭 몸체는 늘 마운트해 두고 가린다.
import { Show, createEffect, createMemo, createRenderEffect, createSignal, mapArray, onCleanup, untrack } from 'solid-js';
import { Dynamic } from 'solid-js/web';
import { connectHost, hostState, online } from '../core/devices';
import { deviceOf, type Device } from '../core/ref';
import { t } from '../i18n';
import { allTabs, findTab, viewAt, visibleWorkspaces } from '../state/actions';
import type { Tab } from '../state/model';
import { focusTab, state } from '../state/store';
import { getTabKind } from '../tabs/registry';
import { WindowContext, windowIdOf, winOf, type AppWindow } from '../ui/windows';
import { areaOf } from './area';

/** 메인 창의 틀이 한 번 단다. 몸체는 스스로 자기 창의 층에 들어가므로 이 자리에는 아무것도 그리지 않는다. */
export function Bodies() {
  // 새 창에 있던 탭은 그 창이 처음 열린 뒤에 만든다(크기를 재고 초점을 받을 자리가 있어야 한다). 한번 만든 몸체는 탭이 닫힐 때까지 둔다.
  const ids = createMemo<string[]>(
    (prev) => {
      const kept = new Set(prev);
      return allTabs(state)
        .map((tab) => tab.id)
        .filter((id) => kept.has(id) || areaOf(findTab(state, id)!.window)?.layer());
    },
    [],
    { equals: (a, b) => a.length === b.length && a.every((x, i) => x === b[i]) },
  );
  const frames = mapArray(ids, (id) => BodyFrame({ id }));
  createRenderEffect(() => void frames());
  return null;
}

/**
 * 몸체를 다른 창의 층으로 옮긴다. 요소를 다른 문서로 옮기면 안쪽의 스크롤 자리가 풀리고 영상 · 소리가 멈춘다. 재생은 바로 잇고, 스크롤을
 * 되돌리는 함수를 돌려준다(가려진 요소에는 스크롤을 줄 수 없어 보인 뒤에 부른다).
 */
function carry(node: HTMLElement, layer: HTMLElement): () => void {
  const scrolled: [Element, number, number][] = [];
  // 옮겨 갈 창이 열리는 동안 가려 두었다. 가려진 요소의 스크롤은 0으로 읽히므로 읽는 동안만 편다.
  const { hidden } = node;
  const style = node.style.cssText;
  node.hidden = false;
  node.style.inset = '0';
  for (const el of node.querySelectorAll('*')) if (el.scrollTop || el.scrollLeft) scrolled.push([el, el.scrollTop, el.scrollLeft]);
  node.style.cssText = style;
  node.hidden = hidden;
  const playing = [...node.querySelectorAll<HTMLMediaElement>('video, audio')].filter((m) => !m.paused);
  layer.append(node);
  for (const m of playing) void m.play().catch(() => undefined);
  return () => {
    for (const [el, top, left] of scrolled) {
      el.scrollTop = top;
      el.scrollLeft = left;
    }
  };
}

function BodyFrame(props: { id: string }) {
  const place = createMemo(() => findTab(state, props.id));
  const view = () => {
    const p = place();
    return p ? viewAt(state, p) : undefined;
  };
  const area = () => {
    const p = place();
    return p ? areaOf(p.window) : undefined;
  };
  // 몸체가 지금 놓인 창. 요소를 옮긴 뒤에 바뀌고, 그때 안쪽의 리스너와 재기가 새 창으로 따라간다.
  const [host, setHost] = createSignal<AppWindow>(winOf(untrack(() => area()!.layer()!)));
  const here = () => !!place() && windowIdOf(host()) === place()!.window;
  const active = () => {
    const p = place();
    return !!p && view()?.groups[p.groupId]?.activeTabId === p.tab.id;
  };
  const shown = () => active() && here() && (place()!.window !== null || (state.center === 'tabs' && visibleWorkspaces(state).includes(place()!.path)));
  // 창마다 하나씩이다. 새 창을 보는 동안에도 메인 창에서 보던 탭은 그대로 그 창의 초점 탭이다.
  const rect = () => (place() ? area()?.rects().get(place()!.groupId) : undefined);
  const focused = createMemo<boolean>((prev) => {
    if (!shown() || view()!.focusGroupId !== place()!.groupId) return false;
    // 갓 열린 창에서는 자리가 잡혀 몸체가 보인 뒤에 초점을 준다(가려진 요소는 초점을 받지 못한다).
    return place()!.window === null ? state.focusPath === place()!.path : prev || !!rect();
  }, false);
  const kind = () => (place() ? getTabKind(place()!.tab.kind) : undefined);
  const device = () => deviceOf(place()?.path);
  // 몸체에 넘기는 탭·종류는 마지막 값을 쥔다. 탭이 닫히는 그 갱신에서 몸체 안 계산이 먼저 돌아 사라진 값을 읽으면(Show의
  // keyed 접근자) 오류가 나 갱신 전체가 멈춘다(탭이 닫히지 않는다).
  const lastTab = createMemo<Tab | undefined>((prev) => place()?.tab ?? prev);
  const lastKind = createMemo<ReturnType<typeof getTabKind>>((prev) => kind() ?? prev);
  let node!: HTMLDivElement;
  onCleanup(() => node.remove());
  // 만든 요소는 아래에서 층에 직접 넣는다.
  WindowContext.Provider({
    value: host,
    get children() {
      return (
        <div
          ref={node}
          class="body"
          data-tab={props.id}
          hidden={!shown() || !rect()}
          style={
            rect()
              ? {
                  left: `${rect()!.left}px`,
                  top: `${rect()!.top}px`,
                  width: `${rect()!.width}px`,
                  height: `${rect()!.height}px`,
                  'border-radius': rect()!.radius,
                }
              : undefined
          }
          onPointerDown={() => focusTab(props.id)}
        >
          <OfflineBand host={device()} />
          <Show when={place()}>
            <Show when={kind()} fallback={<div class="vbody">{lastTab()?.title}</div>}>
              {/* 끊긴 동안 입력을 막는다. 브라우저 탭은 이 기기에서 도는 페이지라 그대로 둔다. */}
              <div class="bodyin" inert={!online(device()) && lastTab()?.kind !== 'browser'}>
                <Dynamic component={lastKind()!.Body} tab={lastTab() as never} visible={shown()} focused={focused()} />
              </div>
            </Show>
          </Show>
        </div>
      );
    },
  });
  let restoreScroll: (() => void) | undefined;
  createRenderEffect(() => {
    const layer = area()?.layer();
    if (!layer || node.parentElement === layer) return;
    restoreScroll = carry(node, layer);
    setHost(winOf(layer));
  });
  createEffect(() => {
    if (!shown() || !rect()) return;
    restoreScroll?.();
    restoreScroll = undefined;
  });
}

/** 끊긴 원격 탭 위의 띠. 저절로 다시 붙는 중이 아니면 '다시 연결'을 둔다(spec/02 6.12절). */
function OfflineBand(props: { host: Device }) {
  const s = () => hostState(props.host);
  const text = () => (s()?.state === 'connecting' ? 'connecting' : s()?.retrying ? 'retrying' : 'offline');
  return (
    <Show when={!online(props.host)}>
      <div class="offband" data-probe="shell.offline">
        <span>{t(`remote.band.${text()}`, [props.host])}</span>
        <span class="sp" />
        <Show when={text() === 'offline'}>
          <button type="button" class="btn2" onClick={() => void connectHost(props.host)}>
            {t('remote.reconnect')}
          </button>
        </Show>
      </div>
    </Show>
  );
}

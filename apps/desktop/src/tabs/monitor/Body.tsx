// 모니터 탭 몸체(spec/02 6.9절, 목업 10 모니터). 탭의 워크스페이스 id로 `monitor.list`를 읽고, `monitor.changed`가 그
// 워크스페이스 것이면 다시 읽는다. 이벤트에는 항목이 없어 다시 읽는 것이 맞다. core 다시 붙기(onReady)에도 다시 읽는다.
// 늦게 돌아온 옛 응답은 버린다(요청 순번). 워크스페이스가 연결되지 않았으면(id 없음) 요청 없이 빈 상태다.
import { For, Match, Switch, createEffect, createSignal, on, onCleanup, untrack } from 'solid-js';
import type { MonitorItem } from '@agentbridge/ui/protocol';
import { on as onEvent, onReady, request } from '../../core/client';
import { t } from '../../i18n';
import { findWorkspace } from '../../state/actions';
import type { Tab } from '../../state/model';
import { errorText, state } from '../../state/store';
import { MonitorCard } from './Cards';
import type { MonitorData } from './model';
import './monitor.css';

type View = { kind: 'loading' } | { kind: 'ready'; items: MonitorItem[] } | { kind: 'error'; message: string };

/** 상대 시각('N분 전')을 새로 그리는 간격. 읽지 않아도 시간은 흐른다. */
const TICK_MS = 30_000;

export function MonitorBody(props: { tab: Tab & { data: MonitorData }; visible: boolean; focused: boolean }) {
  const workspaceId = () => findWorkspace(state, props.tab.data.path)?.workspaceId ?? null;
  const [view, setView] = createSignal<View>({ kind: 'loading' });
  /** 상대 시각의 기준. 읽을 때와 TICK_MS마다 새로 잡는다. */
  const [now, setNow] = createSignal(Date.now());
  let seq = 0;

  const load = async (id: string) => {
    const mine = ++seq;
    try {
      const r = await request('monitor.list', { workspaceId: id });
      if (mine === seq) {
        setNow(Date.now());
        setView({ kind: 'ready', items: r.items });
      }
    } catch (e) {
      if (mine === seq) setView({ kind: 'error', message: errorText(e) });
    }
  };

  const reload = () => {
    const id = workspaceId();
    if (id !== null) void load(id);
  };

  createEffect(
    on(workspaceId, (id) => {
      seq++;
      if (id === null) setView({ kind: 'ready', items: [] });
      else {
        setView({ kind: 'loading' });
        void load(id);
      }
    }),
  );

  // 이벤트·재연결 콜백은 화면을 그리는 흐름 밖에서 불리므로 반응성 추적 밖에서 읽는다.
  const offs = [
    onEvent('monitor.changed', (p) =>
      untrack(() => {
        if (p.workspaceId === workspaceId()) reload();
      }),
    ),
    onReady(() => untrack(reload)),
  ];
  const tick = setInterval(() => setNow(Date.now()), TICK_MS);
  onCleanup(() => {
    offs.forEach((off) => off());
    clearInterval(tick);
  });

  const ready = () => {
    const v = view();
    return v.kind === 'ready' ? v : null;
  };
  const failed = () => {
    const v = view();
    return v.kind === 'error' ? v.message : null;
  };

  return (
    <div class="mon-root" data-probe="monitor.body" data-visible={props.visible} data-focused={props.focused}>
      <Switch>
        <Match when={failed()}>
          {(message) => <div class="mon-empty" data-probe="monitor.error">{t('monitor.loadFailed', [message()])}</div>}
        </Match>
        <Match when={ready()?.items.length === 0}>
          <div class="mon-empty" data-probe="monitor.empty">{t('monitor.empty')}</div>
        </Match>
        <Match when={ready()}>
          {(r) => (
            <div class="mon" data-probe="monitor.list">
              <div class="mgrid">
                <For each={r().items}>{(item) => <MonitorCard item={item} now={now()} />}</For>
              </div>
            </div>
          )}
        </Match>
      </Switch>
    </div>
  );
}

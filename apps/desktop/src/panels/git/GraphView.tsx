// Graph(목업 05 .gbot): 이 브랜치와 그 상류의 커밋 기록. 커밋을 누르면 그 커밋이 첫 부모 대비 바꾼 파일이 아래로 펼쳐진다.
// 기준 브랜치 비교는 두지 않는다(spec/02 6.6절).
import { PushIcon, RefIcon } from './icons';
import { canPush, push } from './actions';
import { For, Show, createEffect, createMemo, createSignal, createUniqueId, onCleanup } from 'solid-js';
import { t } from '../../i18n';
import { openDiffTab, state } from '../../state/store';
import { Chevron } from '../../ui/chevron';
import { Icon } from '../../ui/icons';
import { LoadMore } from '../../ui/loadMore';
import type { Change } from './api';
import { drawRow, lanesBelow, layoutGraph, nodeColor, type GraphDraw, type GraphRow } from './graph';
import type { GitHandle } from './model';
import { FileRow } from './FileRow';
import { commitHover } from './CommitHover';

/** 커밋을 펼쳤을 때 처음 보이는 파일 수(목업 05). 나머지는 '… N개 파일 더'를 눌러 펼친다. */
export const SHOWN_FILES = 8;

function Lanes(props: { draw: GraphDraw }) {
  const mask = createUniqueId();
  return (
    <svg class="ln" width={props.draw.width} height={props.draw.height}>
      <Show when={props.draw.cut}>
        {(cut) => (
          <mask id={mask} maskUnits="userSpaceOnUse">
            <rect width={props.draw.width} height={props.draw.height} fill="white" />
            <circle cx={cut().cx} cy="11" r={cut().r} fill="black" />
          </mask>
        )}
      </Show>
      <g mask={props.draw.cut ? `url(#${mask})` : undefined}>
        <For each={props.draw.paths}>{(p) => <path d={p.d} stroke={p.color} />}</For>
      </g>
      <For each={props.draw.circles}>
        {(c) => <circle cx={c.cx} cy="11" r={c.r} fill={c.fill ?? 'none'} stroke={c.stroke} stroke-width={c.strokeWidth} />}
      </For>
    </svg>
  );
}

function CommitFiles(props: { handle: GitHandle; row: GraphRow }) {
  const h = () => props.handle;
  const sha = () => props.row.commit.sha;
  const [all, setAll] = createSignal(false);
  const files = () => h().view.files[sha()];
  const shown = (list: Change[]) => (all() ? list : list.slice(0, SHOWN_FILES));
  const lane = () => ({ width: lanesBelow(props.row).width, height: 22, paths: lanesBelow(props.row).paths, circles: [] });
  const active = () => {
    const w = state.workspaces.find((x) => x.path === h().workspacePath);
    const g = w?.groups[w.focusGroupId];
    const tab = g?.tabs.find((x) => x.id === g.activeTabId);
    return tab?.kind === 'diff' ? (tab.data as { source?: string; cwd?: string; path?: string; sha?: string }) : null;
  };
  return (
    <>
      <Show when={h().view.filesError[sha()]}>
        {(msg) => (
          <div class="gf in err" data-probe="git.graph.error">
            <Lanes draw={lane()} />
            <span class="pt">{t('git.graph.filesFailed', [msg()])}</span>
          </div>
        )}
      </Show>
      <Show when={files()}>
        {(list) => (
          <>
            <For each={shown(list())}>
              {(c) => (
                <FileRow
                  class="in"
                  probe="git.graph.file"
                  change={c}
                  lead={<Lanes draw={lane()} />}
                  on={active()?.source === 'commit' && active()?.sha === sha() && active()?.path === c.path && active()?.cwd === h().cwd}
                  onOpen={() => openDiffTab({ source: 'commit', cwd: h().cwd, path: c.path, sha: sha() })}
                />
              )}
            </For>
            <Show when={!all() && list().length > SHOWN_FILES}>
              <div class="gf in more" data-probe="git.graph.more" onClick={() => setAll(true)}>
                <Lanes draw={lane()} />
                <span class="pt">{t('git.graph.moreFiles', [list().length - SHOWN_FILES])}</span>
              </div>
            </Show>
          </>
        )}
      </Show>
    </>
  );
}

export function GraphView(props: { handle: GitHandle }) {
  const h = () => props.handle;
  const rows = createMemo(() => layoutGraph(h().view.graph, h().view.status?.branch.oid ?? null));
  const [open, setOpen] = createSignal(true);
  // 커밋 줄 호버 카드(해시는 줄에 두지 않고 카드에서 본다).
  // eslint-disable-next-line solid/reactivity -- 호버 때마다 그 순간의 handle을 읽는다(추적할 일이 아니다).
  const hover = commitHover(h);
  onCleanup(() => hover.dispose());
  // 이 Graph가 보이는 동안만 기록을 읽는다.
  createEffect(() => {
    const handle = h();
    handle.wantGraph(true);
    onCleanup(() => handle.wantGraph(false));
  });
  return (
    <div class="gbot" classList={{ folded: !open() }} data-probe="git.bottom">
      <div class="sec gsec" data-probe="git.graph.head" onClick={() => setOpen(!open())}>
        <Chevron dir={open() ? 'down' : 'right'} kind="toggle" class="cv" />
        {t('git.section.graph')}
        <span class="sp" />
        <button
          type="button"
          class="sa"
          title={t('git.graph.push')}
          data-probe="git.graph.push"
          disabled={!canPush(h())}
          onClick={(e) => {
            e.stopPropagation();
            void push(h());
          }}
        >
          <PushIcon />
        </button>
        <button
          type="button"
          class="sa"
          title={t('git.graph.refresh')}
          data-probe="git.graph.refresh"
          onClick={(e) => {
            e.stopPropagation();
            void h().reloadGraph();
          }}
        >
          <Icon name="reload" size={14} />
        </button>
      </div>
      <Show when={open()}>
        <div class="graph" data-probe="git.graph">
          <For each={rows()}>
            {(row) => (
              <>
                <div
                  class="gc"
                  classList={{ open: h().view.expanded === row.commit.sha }}
                  data-probe="git.graph.commit"
                  data-sha={row.commit.sha}
                  onClick={() => void h().toggleCommit(row.commit.sha)}
                  onMouseEnter={(e) => hover.enter(e.currentTarget, row.commit)}
                  onMouseLeave={() => hover.leave()}
                >
                  <Lanes draw={drawRow(row)} />
                  <span class="t" title={row.commit.subject}>{row.commit.subject}</span>
                  {/* VS Code처럼 첫 참조만 이름까지(넘치면 말줄임표), 나머지는 아이콘만 둔 동그라미다(이름은 마우스를 올리면). */}
                  <For each={row.commit.refs}>
                    {(r, i) => (
                      <span
                        class="ref"
                        classList={{ on: r.kind === 'head', remote: r.kind === 'upstream', other: r.kind === 'local' || r.kind === 'remote', ic: i() > 0 }}
                        style={r.kind === 'local' || r.kind === 'remote' ? { '--ref': nodeColor(row) } : undefined}
                        title={r.name}
                        data-probe="git.graph.ref"
                      >
                        <RefIcon kind={r.kind} />
                        <Show when={i() === 0}>
                          <span class="rn">{r.name}</span>
                        </Show>
                      </span>
                    )}
                  </For>
                </div>
                <Show when={h().view.expanded === row.commit.sha}>
                  <CommitFiles handle={h()} row={row} />
                </Show>
              </>
            )}
          </For>
          <Show when={h().view.graph.length === 0 && !h().view.graphLoading}>
            <div class="gstate">{t('git.graph.empty')}</div>
          </Show>
          <Show when={h().view.hasMore}>
            <LoadMore
              load={() => h().loadMore()}
              watch={() => (h().view.graphLoading ? null : h().view.graph.length)}
              probe="git.graph.loadmore"
              class="gmore"
            />
          </Show>
        </div>
      </Show>
    </div>
  );
}

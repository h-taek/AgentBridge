// Graph(목업 05 .gbot): 이 브랜치와 그 상류의 커밋 기록. 커밋을 누르면 그 커밋이 첫 부모 대비 바꾼 파일이 아래로 펼쳐진다.
// 기준 브랜치 비교는 두지 않는다(spec/02 6.6절).
import { For, Show, createEffect, createMemo, createSignal, onCleanup, onMount } from 'solid-js';
import { t } from '../../i18n';
import { openDiffTab, state } from '../../state/store';
import { Chevron } from '../../ui/chevron';
import type { Change } from './api';
import { drawRow, lanesBelow, layoutGraph, type GraphDraw, type GraphRow } from './graph';
import type { GitHandle } from './model';
import { FileRow } from './FileRow';

/** 커밋을 펼쳤을 때 처음 보이는 파일 수(목업 05). 나머지는 '… N개 파일 더'를 눌러 펼친다. */
export const SHOWN_FILES = 8;

function Lanes(props: { draw: GraphDraw }) {
  return (
    <svg width={props.draw.width} height={props.draw.height}>
      <For each={props.draw.paths}>{(p) => <path d={p.d} stroke={p.color} />}</For>
      <For each={props.draw.circles}>
        {(c) => (
          <circle
            cx={c.cx}
            cy="11"
            r={c.r}
            stroke-width={c.strokeWidth}
            fill={c.fill}
            classList={{ hole: c.hole }}
          />
        )}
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
  // 이 Graph가 보이는 동안만 기록을 읽는다.
  createEffect(() => {
    const handle = h();
    handle.wantGraph(true);
    onCleanup(() => handle.wantGraph(false));
  });
  return (
    <div class="gbot" data-probe="git.bottom">
      <div class="sec gsec" data-probe="git.graph.head" onClick={() => setOpen(!open())}>
        <Chevron dir={open() ? 'down' : 'right'} kind="toggle" class="cv" />
        {t('git.section.graph')}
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
                >
                  <Lanes draw={drawRow(row)} />
                  <span class="t" title={row.commit.subject}>{row.commit.subject}</span>
                  <For each={row.commit.refs}>
                    {(r) => (
                      <span class="ref" classList={{ on: r.kind === 'head' }} data-probe="git.graph.ref">
                        {r.name}
                      </span>
                    )}
                  </For>
                  <span class="h">{row.commit.shortSha}</span>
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
            <LoadMore handle={h()} />
          </Show>
        </div>
      </Show>
    </div>
  );
}

/** 목록 끝 표시. 스크롤해서 보이면 다음 묶음을 읽는다. 읽은 뒤에도 보이면(목록이 짧으면) 또 읽는다. */
function LoadMore(props: { handle: GitHandle }) {
  let el!: HTMLDivElement;
  onMount(() => {
    if (typeof IntersectionObserver === 'undefined') return;
    const scroller = (): HTMLElement | null => {
      for (let p = el.parentElement; p; p = p.parentElement) {
        if (/(auto|scroll)/.test(getComputedStyle(p).overflowY)) return p;
      }
      return null;
    };
    const load = async () => {
      // 줄이 붙는 동안 스크롤이 맨 아래에 붙어 따라가면 끝 표시가 계속 보여 남은 묶음을 한꺼번에 읽는다.
      // 읽기 전 스크롤 자리로 되돌려 새 줄이 아래에 붙게 한다.
      const sc = scroller();
      const top = sc?.scrollTop;
      await props.handle.loadMore();
      if (sc && top !== undefined) sc.scrollTop = top;
    };
    const io = new IntersectionObserver((entries) => {
      if (entries.some((e) => e.isIntersecting)) void load();
    });
    io.observe(el);
    // 읽기가 끝나 줄이 늘면 다시 걸어, 아직 끝이 보이면 이어서 읽게 한다(관찰을 새로 걸면 첫 판정을 다시 낸다).
    createEffect(() => {
      if (props.handle.view.graphLoading) return;
      void props.handle.view.graph.length;
      io.unobserve(el);
      io.observe(el);
    });
    onCleanup(() => io.disconnect());
  });
  return <div ref={el} class="gmore" data-probe="git.graph.loadmore" aria-hidden="true" />;
}

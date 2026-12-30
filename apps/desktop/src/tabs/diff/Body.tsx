// diff 탭 몸체(계획 D6.2, spec/02 6.6절, 목업 10 .dv · 목업 05 줄 메모 · 목업 11 memo).
// - 내용: `gitFileVersions`로 옛·새 글을 받아 줄 diff를 만든다. 통합 보기가 기본이고 머리 단추로 나란히 보기로 바꾼다.
// - 다시 읽기: 탭을 다시 고를 때, 창 초점이 돌아올 때, 파일 감시(worktree), Git 변경 알림(worktree·staged).
//   commit은 바뀌지 않으므로 탭을 다시 고를 때만 읽는다.
// - 줄 메모: 줄 번호를 누르면 고르고, Shift를 누른 채 같은 쪽 번호를 누르면 범위가 된다. 다시 읽은 뒤에는
//   고른 줄을 쪽·줄 번호·내용으로 찾아 따라간다. 못 찾으면 선택은 풀고 메모 글은 남긴다.
// - 메모 칸의 세션 목록은 그 워크스페이스의 하니스 세션 전부다. 보낼 때 끝났으면 `session.sendPrompt` 대신 거절한다.
import { createEffect, createSignal, For, on, onCleanup, onMount, Show, untrack, type JSX } from 'solid-js';
import { coalesced } from '../../coalesced';
import { buildDiffNotePrompt } from '@ergane/ui/payload';
import type { SessionListItem } from '@ergane/ui/protocol';
import { request } from '../../core/client';
import { t } from '../../i18n';
import { openMenu, toast } from '../../overlays';
import { onFsChanges } from '../../panels/files/api';
import { githubPrFileVersions } from '../../panels/github/api';
import { gitFileVersions, onGitChanged } from '../../panels/git/api';
import { acquireWatch, needsWorkTree } from '../../panels/git/watcher';
import { findTab, sessionIdOf } from '../../state/actions';
import type { DiffSource, Tab } from '../../state/model';
import { errorText, state } from '../../state/store';
import { Chevron } from '../../ui/chevron';
import { HeadRow } from '../../ui/controls';
import { StatusDot } from '../../ui/dot';
import { Icon } from '../../ui/icons';
import '../../ui/ui.css';
import { diffLines, hunks, sideBySide, type DiffLine, type Hunk } from './diff';
import { blockFilePath } from './path';
import { buildIndex, locateUnique, markAt, type LineIndex, type Mark } from './locate';
import './diff.css';

type Load =
  | { kind: 'loading' }
  | { kind: 'binary' }
  /** `final`이면 확인해도 열 수 없는 크기다. */
  | { kind: 'large'; final: boolean }
  | { kind: 'error'; message: string }
  | { kind: 'ready'; hunks: Hunk[]; index: LineIndex };

/**
 * 고른 줄 범위. `anchor`·`to`는 현재 묶음 안 줄 번호다(다시 읽으면 표식으로 새로 맞춘다).
 * `a`·`b`는 처음 누른 줄과 끝 줄의 표식이다.
 */
interface Sel {
  hunk: number;
  anchor: number;
  to: number;
  side: 'old' | 'new';
  a: Mark;
  b: Mark;
}

const hasNo = (line: DiffLine, side: 'old' | 'new') => (side === 'old' ? line.oldNo !== undefined : line.newNo !== undefined);

/** 전체 줄 자리를 묶음 안 (묶음 번호, 줄 번호)로. 묶음에 없으면 null(화면에 없는 줄은 고를 수 없다). */
function viewOf(hks: Hunk[], k: number): { h: number; i: number } | null {
  for (let h = 0; h < hks.length; h++) {
    const i = k - hks[h].start;
    if (i >= 0 && i < hks[h].lines.length) return { h, i };
  }
  return null;
}

export function DiffBody(props: { tab: Tab & { data: DiffSource }; visible: boolean; focused: boolean }) {
  const src = () => props.tab.data;
  const workspacePath = () => findTab(state, props.tab.id)?.path ?? null;
  // 저장소 뿌리(`root`)는 응답에서 받는다. 메모 블록의 파일 경로와 감시 알림의 절대 경로가 이 뿌리를 쓴다.
  const [repoRoot, setRepoRoot] = createSignal<string | null>(null);
  const blockPath = () => {
    const root = repoRoot();
    return root === null ? src().path : blockFilePath(root, workspacePath(), src().path);
  };

  const [load, setLoad] = createSignal<Load>({ kind: 'loading' });
  const [mode, setMode] = createSignal<'unified' | 'split'>('unified');
  /** 본문이 스크롤돼 머리 줄 아래로 글이 깔리면 머리 아래에 선을 긋는다. */
  const [scrolled, setScrolled] = createSignal(false);
  const [current, setCurrent] = createSignal(0);
  const [sel, setSel] = createSignal<Sel | null>(null);
  const [note, setNote] = createSignal('');
  /** 고른 줄이 사라져 남겨 둔 메모 글. 다른 줄을 고르면 그 칸으로 옮긴다. */
  const [lost, setLost] = createSignal<string | null>(null);
  const [chosen, setChosen] = createSignal<string | null>(null);
  const [sending, setSending] = createSignal(false);
  const hunksNow = () => {
    const l = load();
    return l.kind === 'ready' ? l.hunks : [];
  };
  const indexNow = () => {
    const l = load();
    return l.kind === 'ready' ? l.index : null;
  };

  // ─── 다시 읽기 ───

  /** 고른 줄을 새 묶음에서 찾는다. 찾으면 따라가고, 못 찾으면 선택을 풀고 글을 남기고 알린다. */
  const followSelection = (next: Hunk[], index: LineIndex) => {
    const s = sel();
    if (!s) return;
    // 끝점 둘 다 파일 전체에서 하나여야 하고, 그 뒤에 같은 묶음인지 본다.
    const a = locateUnique(index, s.a, s.side);
    const b = locateUnique(index, s.b, s.side);
    const va = a ? viewOf(next, index.opAt.get(a)!) : null;
    const vb = b ? viewOf(next, index.opAt.get(b)!) : null;
    if (va && vb && va.h === vb.h) {
      setSel({ ...s, hunk: va.h, anchor: va.i, to: vb.i });
      return;
    }
    loseSelection();
  };

  const loseSelection = () => {
    if (!sel()) return;
    setSel(null);
    const kept = note();
    setNote('');
    setLost(kept.trim() ? kept : null);
    void toast({ kind: 'warn', message: t('diff.selectionLost') });
  };

  /** 큰 파일 안내에서 사용자가 열기를 확인했다. 이 탭은 이후 확인 없이 읽는다. */
  let forced = false;
  let closed = false;
  onCleanup(() => (closed = true));
  // 알림이 읽는 것보다 자주 와도 읽기가 겹치지 않는다.
  // eslint-disable-next-line solid/reactivity -- 반응 범위 밖에서 부르고, 신호는 `untrack`으로 읽는다
  const reload = coalesced(async () => {
    if (closed) return;
    const s = untrack(src);
    const force = forced;
    try {
      const r =
        s.source === 'pr'
          ? await githubPrFileVersions(s.cwd, s.number, s.path, (s as { repo?: string }).repo, force)
          : await gitFileVersions(s.cwd, s.path, s.source, s.source === 'commit' ? s.sha : undefined, force);
      if (closed) return;
      setRepoRoot(r.root);
      if (r.binary) {
        setLoad({ kind: 'binary' });
        loseSelection();
      } else if (r.tooLarge) {
        setLoad({ kind: 'large', final: force });
        loseSelection();
      } else {
        const ops = diffLines(r.old, r.new);
        const next = hunks(ops);
        const index = buildIndex(ops);
        setLoad({ kind: 'ready', hunks: next, index });
        followSelection(next, index);
      }
    } catch (e) {
      if (closed) return;
      setLoad({ kind: 'error', message: errorText(e) });
      loseSelection();
    }
  });

  onMount(() => {
    void reload();
    const onWindowFocus = () => {
      if (untrack(() => props.visible)) void reload();
    };
    window.addEventListener('focus', onWindowFocus);
    onCleanup(() => window.removeEventListener('focus', onWindowFocus));
  });

  createEffect(
    on(
      () => props.visible,
      (visible, before) => {
        if (visible && before === false) void reload();
      },
      { defer: true },
    ),
  );

  // 감시 콜백은 평범한 변수만 읽는다. 감시할 경로와 보이는지는 아래 효과가 갱신한다.
  let watched: string | null = null;
  let gitWatched: string | null = null;
  let shown = untrack(() => props.visible);
  createEffect(() => {
    const s = src();
    const root = repoRoot();
    watched = s.source === 'worktree' && root !== null ? `${root.replace(/\/$/, '')}/${s.path}` : null;
    gitWatched = s.source === 'worktree' || s.source === 'staged' ? s.cwd : null;
  });
  createEffect(() => {
    shown = props.visible;
  });
  // 알림에서 다시 읽기를 부르는 길은 이 둘뿐이다. 알림 콜백 안에서 신호를 읽지 않도록 `untrack`으로 감싼다.
  const refresh = () => untrack(() => void reload());
  const offFs = onFsChanges((c) => {
    const full = watched;
    if (!full || !shown) return;
    if (c.changes.some((x) => full === x.path || full.startsWith(`${x.path}/`))) refresh();
  });
  onCleanup(offFs);
  // Git 변경 알림은 백엔드가 지켜보는 저장소의 것만 온다. 이 탭이 열려 있는 동안 그 저장소의 감시를 잡는다.
  createEffect(() => {
    const s = src();
    if (s.source === 'worktree' || s.source === 'staged') onCleanup(acquireWatch(s.cwd, needsWorkTree(s.cwd)));
  });
  const offGit = onGitChanged((cwd) => {
    if (gitWatched !== null && shown && cwd === gitWatched) refresh();
  });
  onCleanup(offGit);

  // ─── 줄 고르기 ───

  const rangeOf = () => {
    const s = sel();
    if (!s) return null;
    return { hunk: s.hunk, from: Math.min(s.anchor, s.to), to: Math.max(s.anchor, s.to), side: s.side };
  };

  const pick = (h: number, i: number, side: 'old' | 'new', shift: boolean) => {
    const line = hunksNow()[h]?.lines[i];
    if (!line || !hasNo(line, side)) return;
    const cur = sel();
    if (shift && cur && cur.hunk === h && cur.side === side) {
      const idx = indexNow();
      if (!idx) return;
      setSel({ ...cur, to: i, b: markAt(idx, line, side) });
      return;
    }
    const idx = indexNow();
    if (!idx) return;
    const mark = markAt(idx, line, side);
    setSel({ hunk: h, anchor: i, to: i, side, a: mark, b: mark });
    // 남겨 둔 글이 있으면 새 칸으로 옮기고, 없으면 빈 칸으로 연다.
    setNote(lost() ?? '');
    setLost(null);
    setChosen(defaultSession());
  };

  /** 고른 범위의 줄 번호와 코드. 고른 쪽 번호가 있는 줄만 센다. */
  const rangeInfo = () => {
    const r = rangeOf();
    if (!r) return null;
    const lines = hunksNow()[r.hunk].lines.slice(r.from, r.to + 1).filter((l) => hasNo(l, r.side));
    if (!lines.length) return null;
    const nums = lines.map((l) => (r.side === 'old' ? l.oldNo! : l.newNo!));
    return { start: nums[0], end: nums[nums.length - 1], code: lines.map((l) => l.text).join('\n'), side: r.side };
  };

  // ─── 메모 보낼 세션 ───

  /** 그 워크스페이스의 하니스 세션 전부(셸 제외). 끝난 세션도 든다(보낼 때 거절한다). */
  const harnessSessions = (): SessionListItem[] => {
    const ws = workspacePath();
    if (!ws) return [];
    return (state.sessions[ws] ?? []).filter((s) => s.model !== null);
  };

  const focusedSessionId = () => {
    const w = state.workspaces.find((x) => x.path === workspacePath());
    const group = w ? w.groups[w.focusGroupId] : undefined;
    const tab = group?.tabs.find((x) => x.id === group.activeTabId);
    return tab ? sessionIdOf(tab) : null;
  };

  /** 초점 세션(실행 중이면), 없으면 실행 중인 첫 세션, 그것도 없으면 목록의 첫 세션. */
  const defaultSession = () => {
    const all = harnessSessions();
    const running = all.filter((s) => s.running);
    const focus = focusedSessionId();
    return running.find((s) => s.sessionId === focus)?.sessionId ?? running[0]?.sessionId ?? all[0]?.sessionId ?? null;
  };

  const sessionName = (s: SessionListItem) => s.title ?? s.model ?? '';

  let sessionPick: HTMLButtonElement | undefined;
  // 목업 11 · memo: 공용 메뉴로 이 워크스페이스의 세션을 보인다. 고른 세션에 ✓, 열 때 그 세션부터 짚고, 닫히면 이 단추로 돌아온다.
  const openPicker = async () => {
    const btn = sessionPick!;
    const picked = await openMenu(
      btn.getBoundingClientRect(),
      harnessSessions().map((s) => ({
        id: s.sessionId,
        label: sessionName(s),
        checked: chosen() === s.sessionId,
        dot: { harness: s.model!, activity: s.activity, closed: !s.running },
      })),
      { probe: 'overlay.memo', highlight: chosen() ?? undefined, returnFocus: btn },
    );
    if (picked) setChosen(picked);
  };

  const send = async () => {
    const r = rangeOf();
    const info = rangeInfo();
    const sid = chosen();
    if (!r || !info || !sid || !note().trim() || sending()) return;
    const target = harnessSessions().find((s) => s.sessionId === sid);
    if (!target?.running) {
      void toast({ kind: 'error', message: t('diff.sessionClosed') });
      return;
    }
    setSending(true);
    try {
      await request('session.sendPrompt', {
        sessionId: sid,
        text: buildDiffNotePrompt({
          file: blockPath(),
          startLine: info.start,
          endLine: info.end,
          side: info.side,
          code: info.code,
          note: note(),
        }),
      });
      setSel(null);
      setNote('');
    } catch (e) {
      void toast({ kind: 'error', message: errorText(e) });
    } finally {
      setSending(false);
    }
  };

  const cancel = () => {
    setSel(null);
    setNote('');
  };

  // ─── 그리기 ───

  /** 메모 칸(목업 05 .frow > .note). 통합 보기에서는 그 줄의 색을 이어받고 코드 열 아래에서 시작한다. */
  const Composer = (props: { tint?: string; split?: boolean }) => {
    const current = () => harnessSessions().find((s) => s.sessionId === chosen());
    return (
      <div class="dt-cmt" data-probe="diff.note">
        <div class={`dt-frow${props.tint === 'add' || props.tint === 'del' ? ` dt-${props.tint}` : ''}`} classList={{ 'dt-frow-split': props.split }}>
          <div class="dt-note ovf">
            <textarea
              class="dt-nt ovfield"
              data-probe="diff.note.textarea"
              placeholder={t('diff.notePlaceholder')}
              value={note()}
              onInput={(e) => setNote(e.currentTarget.value)}
              onKeyDown={(e) => {
                if (e.key === 'Escape') cancel();
              }}
              ref={(el) => queueMicrotask(() => el.focus())}
            />
            <div class="dt-foot">
              <button
                type="button"
                class="dt-pick"
                data-probe="diff.note.session"
                ref={sessionPick}
                onClick={() => void openPicker()}
                onKeyDown={(e) => {
                  if (e.key !== 'Enter' && e.key !== ' ') return;
                  e.preventDefault();
                  void openPicker();
                }}
                title={t('diff.sessionPick')}
              >
                <Show when={current()} fallback={<span>{t('diff.noSession')}</span>}>
                  {(c) => (
                    <>
                      <StatusDot harness={c().model!} activity={c().activity} closed={!c().running} size={12} />
                      <span class="dt-nm">{sessionName(c())}</span>
                    </>
                  )}
                </Show>
                <Chevron dir="down" kind="dropdown" />
              </button>
              <span class="dt-sp" />
              <button type="button" class="dt-cancel btn2" data-probe="diff.note.cancel" onClick={cancel}>
                {t('diff.cancel')}
              </button>
              <button
                type="button"
                class="dt-send btn2 pri"
                data-probe="diff.note.send"
                disabled={!current() || !note().trim() || sending()}
                onClick={() => void send()}
              >
                {t('diff.send')}
              </button>
            </div>
          </div>
        </div>
      </div>
    );
  };

  const isSelected = (h: number, i: number) => {
    const r = rangeOf();
    return !!r && r.hunk === h && i >= r.from && i <= r.to;
  };
  const composerAfter = (h: number, i: number) => {
    const r = rangeOf();
    return !!r && r.hunk === h && r.to === i;
  };

  const addHere = (h: number, i: number) => {
    const line = hunksNow()[h].lines[i];
    pick(h, i, line.newNo !== undefined ? 'new' : 'old', false);
  };

  const unifiedRow = (line: DiffLine, h: number, i: number) => (
    <>
      <div class={`dt-line dt-${line.kind}`} classList={{ 'dt-sel': isSelected(h, i) }} data-probe="diff.row">
        <b data-probe="diff.gutter" onClick={(e) => pick(h, i, 'old', e.shiftKey)}>
          {line.oldNo ?? ''}
        </b>
        <b data-probe="diff.gutter" onClick={(e) => pick(h, i, 'new', e.shiftKey)}>
          {line.newNo ?? ''}
        </b>
        <i>{line.kind === 'add' ? '+' : line.kind === 'del' ? '−' : ''}</i>
        <span class="dt-code">{line.text}</span>
        <Show when={line.kind !== 'meta'}>
          {/* 메모 칸이 이 줄 아래에 열려 있으면 '−'로 늘 보이고, 누르면 닫는다. */}
          <span
            class="dt-plus"
            classList={{ 'dt-open': composerAfter(h, i) }}
            data-probe="diff.add"
            title={composerAfter(h, i) ? t('diff.cancel') : t('diff.addNote')}
            onClick={() => (composerAfter(h, i) ? cancel() : addHere(h, i))}
          >
            <Icon name={composerAfter(h, i) ? 'minus' : 'plus'} size={12} />
          </span>
        </Show>
      </div>
      <Show when={composerAfter(h, i)}>
        <Composer tint={line.kind} />
      </Show>
    </>
  );

  const splitHunk = (hk: Hunk, h: number) => (
    <For each={sideBySide(hk.lines)}>
      {(pair) => {
        const li = pair.left ? hk.lines.indexOf(pair.left) : -1;
        const ri = pair.right ? hk.lines.indexOf(pair.right) : -1;
        const cell = (line: DiffLine | null, side: 'old' | 'new', idx: number) => (
          <div
            class={`dt-half dt-${line ? line.kind : 'empty'}`}
            classList={{ 'dt-sel': idx >= 0 && isSelected(h, idx) }}
            data-probe="diff.row"
          >
            <Show when={line}>
              {(l) => (
                <>
                  <b data-probe="diff.gutter" onClick={(e) => pick(h, idx, side, e.shiftKey)}>
                    {side === 'old' ? (l().oldNo ?? '') : (l().newNo ?? '')}
                  </b>
                  <i>{l().kind === 'add' ? '+' : l().kind === 'del' ? '−' : ''}</i>
                  <span class="dt-code">{l().text}</span>
                </>
              )}
            </Show>
          </div>
        );
        return (
          <>
            <div class="dt-split">
              {cell(pair.left, 'old', li)}
              {cell(pair.right, 'new', ri)}
            </div>
            <Show when={(li >= 0 && composerAfter(h, li)) || (ri >= 0 && composerAfter(h, ri))}>
              <Composer split />
            </Show>
          </>
        );
      }}
    </For>
  );

  const goHunk = (delta: number) => {
    const n = hunksNow().length;
    if (!n) return;
    const next = Math.min(n - 1, Math.max(0, current() + delta));
    setCurrent(next);
    const el = document.querySelector<HTMLElement>(`[data-probe="diff.hunk"][data-hunk="${next}"]`);
    el?.scrollIntoView({ block: 'start' });
  };

  const body = (): JSX.Element => {
    const l = load();
    if (l.kind === 'binary') return <div class="dt-msg">{t('diff.binary')}</div>;
    if (l.kind === 'large')
      return (
        <div class="dt-msg">
          {t(l.final ? 'editor.tooLargeToOpen' : 'diff.tooLarge')}
          <Show when={!l.final}>
            <button
              type="button"
              class="btn2"
              data-probe="diff.openAnyway"
              onClick={() => {
                forced = true;
                void reload();
              }}
            >
              {t('editor.openAnyway')}
            </button>
          </Show>
        </div>
      );
    if (l.kind === 'error') return <div class="dt-msg">{t('diff.loadFailed', [l.message])}</div>;
    if (l.kind === 'loading') return null;
    if (!l.hunks.length) return <div class="dt-msg">{t('diff.noChange')}</div>;
    return (
      <div class="dt-file">
        <For each={l.hunks}>
          {(hk, h) => (
            <>
              <div class="dt-hunk" data-probe="diff.hunk" data-hunk={h()}>
                {hk.header}
              </div>
              <Show when={mode() === 'unified'} fallback={splitHunk(hk, h())}>
                <For each={hk.lines}>{(line, i) => <>{unifiedRow(line, h(), i())}</>}</For>
              </Show>
            </>
          )}
        </For>
      </div>
    );
  };

  return (
    <div class="diff-tab diff-root" data-probe="diff.body">
      <HeadRow>
        <div class="dt-head" classList={{ scrolled: scrolled() }} data-probe="diff.head">
          <span class="dt-path">{src().path}</span>
          <span class="dt-sp" />
          <button
            type="button"
            class="dt-btn"
            data-probe="diff.head.prev"
            title={t('diff.prevChange')}
            onClick={() => goHunk(-1)}
          >
            <Chevron dir="up" kind="dropdown" />
          </button>
          <button
            type="button"
            class="dt-btn"
            data-probe="diff.head.next"
            title={t('diff.nextChange')}
            onClick={() => goHunk(1)}
          >
            <Chevron dir="down" kind="dropdown" />
          </button>
          <button
            type="button"
            class="dt-btn"
            data-probe="diff.head.split"
            title={t('diff.split')}
            aria-pressed={mode() === 'split'}
            onClick={() => setMode(mode() === 'split' ? 'unified' : 'split')}
          >
            <Icon name="split" size={15} />
          </button>
        </div>
      </HeadRow>
      <div class="dt-scroll" onScroll={(e) => setScrolled(e.currentTarget.scrollTop > 0)}>
        <Show when={lost()}>
          {(text) => (
            <div class="dt-msg" data-probe="diff.lost">
              {t('diff.lostNote')} <span class="dt-lost-text">{text()}</span>
            </div>
          )}
        </Show>
        <div class="dt-body" data-probe="diff.list">
          {body()}
        </div>
      </div>
    </div>
  );
}

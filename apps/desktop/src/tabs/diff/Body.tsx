// diff 탭 몸체(계획 D6.2, spec/02 6.6절, 목업 10 .dv · 목업 05 줄 메모 · 목업 11 memo).
// - 내용: `gitFileVersions`로 옛·새 글을 받아 줄 diff를 만든다. 통합 보기가 기본이고 머리 단추로 나란히 보기로 바꾼다.
// - 다시 읽기: 탭을 다시 고를 때, 창 초점이 돌아올 때, 파일 감시(worktree), Git 변경 알림(worktree·staged).
//   commit은 바뀌지 않으므로 탭을 다시 고를 때만 읽는다.
// - 줄 메모: 줄 번호를 누르면 고르고, Shift를 누른 채 같은 쪽 번호를 누르면 범위가 된다. 다시 읽은 뒤에는
//   고른 줄을 쪽·줄 번호·내용으로 찾아 따라간다. 못 찾으면 선택은 풀고 메모 글은 남긴다.
// - 메모 칸의 세션 목록은 그 워크스페이스의 하니스 세션 전부다. 보낼 때 끝났으면 `session.sendPrompt` 대신 거절한다.
import { createEffect, createSignal, For, on, onCleanup, onMount, Show, untrack, type JSX } from 'solid-js';
import { buildDiffNotePrompt } from '@agentbridge/ui/payload';
import type { SessionListItem } from '@agentbridge/ui/protocol';
import { request } from '../../core/client';
import { t } from '../../i18n';
import { openPopover, toast } from '../../overlays';
import { onFsChanges } from '../../panels/files/api';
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
import { diffLines, hunks, sideBySide, type DiffLine, type Hunk, type LineKind } from './diff';
import { blockFilePath } from './path';
import './diff.css';

type Load =
  | { kind: 'loading' }
  | { kind: 'pr' }
  | { kind: 'binary' }
  | { kind: 'large' }
  | { kind: 'error'; message: string }
  | { kind: 'ready'; hunks: Hunk[]; ops: DiffLine[] };

/**
 * 줄을 다시 찾는 표식. 종류·글과 함께, 고른 쪽 파일에서 바로 앞 두 줄·바로 뒤 두 줄의 글을 든다.
 * 같은 글이 여러 곳에 있어도(닫는 중괄호, 빈 줄) 이웃까지 같아야 같은 줄로 본다.
 */
interface Mark {
  kind: LineKind;
  text: string;
  before: string[];
  after: string[];
}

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

/** 고른 쪽 파일의 줄만(번호가 있는 줄), 파일 순서대로. */
const sideSeq = (ops: DiffLine[], side: 'old' | 'new') => ops.filter((l) => hasNo(l, side));

/** 줄의 표식. `line`은 `ops`의 줄이어야 하고 고른 쪽 번호가 있어야 한다. */
function markOf(ops: DiffLine[], line: DiffLine, side: 'old' | 'new'): Mark {
  const seq = sideSeq(ops, side);
  const at = seq.indexOf(line);
  return {
    kind: line.kind,
    text: line.text,
    before: seq.slice(Math.max(0, at - 2), at).map((l) => l.text),
    after: seq.slice(at + 1, at + 3).map((l) => l.text),
  };
}

/** 현재 줄의 이웃이 표식의 이웃을 포함하는지(앞은 끝에 맞대고, 뒤는 처음에 맞댄다). 파일 끝 쪽은 표식이 짧을 수 있다. */
function neighborsMatch(cur: Mark, m: Mark): boolean {
  const beforeOk =
    cur.before.length >= m.before.length && cur.before.slice(cur.before.length - m.before.length).every((t, i) => t === m.before[i]);
  const afterOk = cur.after.length >= m.after.length && m.after.every((t, i) => cur.after[i] === t);
  return beforeOk && afterOk;
}

/** 표식과 맞는 줄이 `ops`의 `[from, to)` 안에 정확히 하나면 그 자리, 없거나 여럿이면 null. */
function locateUnique(ops: DiffLine[], m: Mark, side: 'old' | 'new', from = 0, to = ops.length): number | null {
  const hits: number[] = [];
  for (let k = from; k < to; k++) {
    const l = ops[k];
    if (l.kind !== m.kind || l.text !== m.text || !hasNo(l, side)) continue;
    if (neighborsMatch(markOf(ops, l, side), m)) hits.push(k);
  }
  return hits.length === 1 ? hits[0] : null;
}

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
  const opsNow = () => {
    const l = load();
    return l.kind === 'ready' ? l.ops : [];
  };

  // ─── 다시 읽기 ───

  /** 고른 줄을 새 묶음에서 찾는다. 찾으면 따라가고, 못 찾으면 선택을 풀고 글을 남기고 알린다. */
  const followSelection = (next: Hunk[], ops: DiffLine[]) => {
    const s = sel();
    if (!s) return;
    const a = locateUnique(ops, s.a, s.side);
    const va = a === null ? null : viewOf(next, a);
    if (va) {
      const hunk = next[va.h];
      const b = locateUnique(ops, s.b, s.side, hunk.start, hunk.start + hunk.lines.length);
      const vb = b === null ? null : viewOf(next, b);
      if (vb && vb.h === va.h) {
        setSel({ ...s, hunk: va.h, anchor: va.i, to: vb.i });
        return;
      }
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

  let seq = 0;
  const reload = async () => {
    const mine = ++seq;
    const s = untrack(src);
    if (s.source === 'pr') {
      setLoad({ kind: 'pr' });
      return;
    }
    try {
      const r = await gitFileVersions(s.cwd, s.path, s.source, s.source === 'commit' ? s.sha : undefined);
      if (mine !== seq) return;
      setRepoRoot(r.root);
      if (r.binary) {
        setLoad({ kind: 'binary' });
        loseSelection();
      } else if (r.tooLarge) {
        setLoad({ kind: 'large' });
        loseSelection();
      } else {
        const ops = diffLines(r.old, r.new);
        const next = hunks(ops);
        setLoad({ kind: 'ready', hunks: next, ops });
        followSelection(next, ops);
      }
    } catch (e) {
      if (mine === seq) {
        setLoad({ kind: 'error', message: errorText(e) });
        loseSelection();
      }
    }
  };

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
      setSel({ ...cur, to: i, b: markOf(opsNow(), line, side) });
      return;
    }
    const mark = markOf(opsNow(), line, side);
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

  const openPicker = (e: MouseEvent) => {
    const anchor = (e.currentTarget as HTMLElement).getBoundingClientRect();
    let close: () => void = () => undefined;
    close = openPopover(anchor, () => (
      <div class="diff-tab" data-probe="diff.memo">
        <div class="dt-note" style={{ padding: '4px 0', width: '240px' }}>
          <For each={harnessSessions()}>
            {(s) => (
              <button
                type="button"
                class="dt-memo-row"
                classList={{ 'dt-closed': !s.running }}
                data-probe="diff.memo.row"
                onClick={() => {
                  setChosen(s.sessionId);
                  close();
                }}
              >
                <span class="dt-ck">{chosen() === s.sessionId ? '✓' : ''}</span>
                <StatusDot harness={s.model!} activity={s.activity} closed={!s.running} size={12} />
                <span>{sessionName(s)}</span>
              </button>
            )}
          </For>
        </div>
      </div>
    ));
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

  const Composer = () => {
    const current = () => harnessSessions().find((s) => s.sessionId === chosen());
    return (
      <div class="dt-cmt" data-probe="diff.note">
        <div class="dt-frow">
          <div class="dt-note">
            <textarea
              class="dt-nt"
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
              <span class="dt-pick" data-probe="diff.note.session" onClick={openPicker} title={t('diff.sessionPick')}>
                <Show when={current()} fallback={<span>{t('diff.noSession')}</span>}>
                  {(c) => (
                    <>
                      <StatusDot harness={c().model!} activity={c().activity} closed={!c().running} size={12} />
                      <span class="dt-nm">{sessionName(c())}</span>
                    </>
                  )}
                </Show>
                <Chevron dir="down" kind="dropdown" />
              </span>
              <span class="dt-sp" />
              <button type="button" class="dt-cancel" data-probe="diff.note.cancel" onClick={cancel}>
                {t('diff.cancel')}
              </button>
              <button
                type="button"
                class="dt-send"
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
          <span class="dt-plus" data-probe="diff.add" title={t('diff.addNote')} onClick={() => addHere(h, i)}>
            <Icon name="plus" size={13} />
          </span>
        </Show>
      </div>
      <Show when={composerAfter(h, i)}>
        <Composer />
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
              <Composer />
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
    if (l.kind === 'pr') return <div class="dt-msg" data-probe="diff.pending">{t('diff.prPending')}</div>;
    if (l.kind === 'binary') return <div class="dt-msg">{t('diff.binary')}</div>;
    if (l.kind === 'large') return <div class="dt-msg">{t('diff.tooLarge')}</div>;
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
        <div class="dt-head" data-probe="diff.head">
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
      <div class="dt-scroll">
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

// diff 탭 몸체(계획 D6.2, spec/02 6.6절, 목업 10 .dv · 목업 05 줄 메모 · 목업 11 memo).
// - 내용: 비교는 백엔드가 하고(`gitDiffOpen`) 바뀐 자리를 받아 그린다. 통합 보기가 기본이고 머리 단추로 나란히 보기로 바꾼다. 파일 크기에
//   상한이 없다(spec/02 6.3절): 줄이 많으면 보이는 줄만 그리고 그 글을 그때 묻는다.
// - 다시 읽기: 탭을 다시 고를 때, 창 초점이 돌아올 때, 파일 감시(worktree), Git 변경 알림(worktree·staged).
//   commit은 바뀌지 않으므로 탭을 다시 고를 때만 읽는다.
// - 줄 메모: 줄 번호를 누르면 고르고, Shift를 누른 채 같은 쪽 번호를 누르면 범위가 된다. 다시 읽은 뒤에는
//   고른 줄을 쪽·내용·이웃 줄로 백엔드가 찾아 따라간다. 못 찾으면 선택은 풀고 메모 글은 남긴다.
// - 메모 칸의 세션 목록은 그 워크스페이스의 하니스 세션 전부다. 보낼 때 끝났으면 `session.sendPrompt` 대신 거절한다.
import { batch, createEffect, createMemo, createSignal, on, onCleanup, onMount, Show, untrack, type JSX } from 'solid-js';
import { coalesced } from '../../coalesced';
import { buildDiffNotePrompt } from '@ergane/ui/payload';
import type { SessionListItem } from '@ergane/ui/protocol';
import { request } from '../../core/client';
import { t } from '../../i18n';
import { openMenu, toast } from '../../overlays';
import { onFsChanges } from '../../panels/files/api';
import { githubPrDiffOpen } from '../../panels/github/api';
import { gitDiffClose, gitDiffLines, gitDiffOpen, onGitChanged, type DiffFollow } from '../../panels/git/api';
import { acquireWatch, needsWorkTree } from '../../panels/git/watcher';
import { findTab, sessionIdOf } from '../../state/actions';
import type { DiffSource, Tab } from '../../state/model';
import { errorText, state } from '../../state/store';
import { Chevron } from '../../ui/chevron';
import { HeadRow } from '../../ui/controls';
import { StatusDot } from '../../ui/dot';
import { Icon } from '../../ui/icons';
import '../../ui/ui.css';
import { Virtual, type VirtualHandle } from '../../ui/virtual';
import { DiffLayout } from './layout';
import { Lines } from './lines';
import { blockFilePath } from './path';
import { NO_EOL, parseChanges, Rows, type DiffLine, type Side } from './rows';
import './diff.css';

type Load =
  | { kind: 'loading' }
  | { kind: 'binary' }
  | { kind: 'large' }
  | { kind: 'noMemory' }
  | { kind: 'error'; message: string }
  /** `rows`는 통합 보기의 줄이다. 고른 줄은 보기와 상관없이 여기의 자리로 센다. `id`는 글을 물어 갈 열린 비교. */
  | { kind: 'ready'; rows: Rows; split: () => Rows; lines: Lines; id?: number };

type Ready = Extract<Load, { kind: 'ready' }>;

/** 고른 줄 범위(한쪽의 줄 번호). `anchor`는 처음 누른 줄, `to`는 끝 줄이다. */
interface Sel {
  side: Side;
  anchor: number;
  to: number;
}

const noOf = (line: DiffLine, side: Side) => (side === 'old' ? line.oldNo : line.newNo);

/** 줄이 이보다 많으면 보이는 줄만 그린다. */
const WHOLE = 20_000;

const lineHeight = () => {
  const css = getComputedStyle(document.documentElement);
  const px = (name: string, fallback: number) => parseFloat(css.getPropertyValue(name)) || fallback;
  return px('--editor-font-size', 12) * px('--editor-line-height', 1.5);
};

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
  const ready = (): Ready | null => {
    const l = load();
    return l.kind === 'ready' ? l : null;
  };
  /** 지금 보기의 줄. */
  const rowsNow = createMemo(() => (mode() === 'split' ? ready()?.split() : ready()?.rows) ?? null);

  // ─── 다시 읽기 ───

  /** 고른 범위의 두 끝을 새 비교에서 찾을 표식. */
  const follow = async (l: Ready, s: Sel): Promise<DiffFollow> => {
    const mark = async (no: number) => {
      const from = Math.max(1, no - 2);
      // 옛 쪽의 바뀌지 않은 줄은 새 쪽의 글로 본다(답에 실린 글이 그쪽에 있다).
      const read = async (at: number) => {
        const mate = s.side === 'old' ? l.rows.mate(at) : null;
        return (await l.lines.read(mate === null ? s.side : 'new', mate ?? at, 1, false))[0];
      };
      const near = await Promise.all(Array.from({ length: 5 }, (_, i) => read(from + i)));
      const at = no - from;
      const has = (x: string | undefined): x is string => x !== undefined;
      return { changed: l.rows.isChanged(s.side, no), text: near[at] ?? '', before: near.slice(0, at).filter(has), after: near.slice(at + 1, at + 3).filter(has) };
    };
    return { side: s.side, marks: [await mark(s.anchor), await mark(s.to)] };
  };

  /** 찾은 두 끝이 같은 묶음에 보이면 따라가고, 아니면 선택을 풀고 글을 남기고 알린다. */
  const applyFollow = (rows: Rows, side: Side, [anchor, to]: (number | null)[]) => {
    const [a, b] = [anchor && rows.rowOf(side, anchor), to && rows.rowOf(side, to)];
    if (anchor && to && a != null && b != null && rows.hunkOf(a) === rows.hunkOf(b)) setSel({ side, anchor, to });
    else loseSelection();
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
  /** 지금 그린 두 쪽의 버전. 그대로면 백엔드가 다시 견주지 않는다. */
  let stamp: string | null = null;
  onCleanup(() => {
    closed = true;
    const id = untrack(ready)?.id;
    if (id !== undefined) void gitDiffClose(untrack(src).cwd, id).catch(() => undefined);
  });
  // 알림이 읽는 것보다 자주 와도 읽기가 겹치지 않는다.
  // eslint-disable-next-line solid/reactivity -- 반응 범위 밖에서 부르고, 신호는 `untrack`으로 읽는다
  const reload = coalesced(async () => {
    if (closed) return;
    const s = untrack(src);
    const force = forced;
    const was = untrack(ready);
    const picked = untrack(sel);
    try {
      const options = { force, known: was ? stamp : null, follow: was && picked ? await follow(was, picked).catch(() => null) : null };
      const r =
        s.source === 'pr'
          ? await githubPrDiffOpen(s.cwd, s.number, s.path, (s as { repo?: string }).repo, options)
          : await gitDiffOpen(s.cwd, s.path, s.source, s.source === 'commit' ? s.sha : undefined, options);
      const { id } = r;
      if (closed) return id === undefined ? undefined : gitDiffClose(s.cwd, id);
      if (r.unchanged) return;
      if (was?.id !== undefined) void gitDiffClose(s.cwd, was.id).catch(() => undefined);
      stamp = r.stamp;
      setRepoRoot(r.root);
      if (r.changes === undefined) {
        setLoad({ kind: r.binary ? 'binary' : r.tooLarge ? 'large' : 'noMemory' });
        loseSelection();
        return;
      }
      const changes = parseChanges(r.changes);
      const rows = new Rows(changes, r.old!, r.new!, false);
      let split: Rows | undefined;
      const lines = new Lines(r.texts ?? null, (side, from, count, whole) =>
        id === undefined ? Promise.resolve([]) : gitDiffLines(s.cwd, id, side, from, count, whole),
      );
      batch(() => {
        setLoad({ kind: 'ready', rows, split: () => (split ??= new Rows(changes, r.old!, r.new!, true)), lines, id });
        // 읽는 사이 다른 줄을 골랐으면 그 줄의 표식은 보내지 않았다.
        if (untrack(sel)) applyFollow(rows, picked?.side ?? 'new', untrack(sel) === picked ? (r.marks ?? []) : []);
      });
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

  /** 고른 범위가 통합 보기에서 차지하는 자리. */
  const rangeOf = createMemo(() => {
    const [s, l] = [sel(), ready()];
    if (!s || !l) return null;
    const [a, b] = [l.rows.rowOf(s.side, s.anchor), l.rows.rowOf(s.side, s.to)];
    return a === null || b === null ? null : { from: Math.min(a, b), to: Math.max(a, b) };
  });

  const pick = (line: DiffLine, side: Side, shift: boolean) => {
    const no = noOf(line, side);
    const rows = ready()?.rows;
    if (no === undefined || !rows) return;
    const cur = sel();
    const hunk = (n: number) => rows.hunkOf(rows.rowOf(side, n) ?? 0);
    if (shift && cur && cur.side === side && hunk(cur.anchor) === hunk(no)) {
      setSel({ ...cur, to: no });
      return;
    }
    setSel({ side, anchor: no, to: no });
    // 남겨 둔 글이 있으면 새 칸으로 옮기고, 없으면 빈 칸으로 연다.
    setNote(lost() ?? '');
    setLost(null);
    setChosen(defaultSession());
  };

  /** 고른 범위의 코드. 뺀 줄은 옛 쪽, 바뀌지 않은 줄은 새 쪽의 글이다. */
  const codeOf = async (l: Ready, s: Sel): Promise<string> => {
    const [start, end] = [Math.min(s.anchor, s.to), Math.max(s.anchor, s.to)];
    if (s.side === 'new') return (await l.lines.read('new', start, end - start + 1, true)).join('\n');
    const out: string[] = [];
    for (let no = start; no <= end; ) {
      const mate = l.rows.mate(no);
      let last = no;
      while (last < end && (mate === null ? l.rows.mate(last + 1) === null : l.rows.mate(last + 1) === mate + (last + 1 - no))) last++;
      for (const x of await l.lines.read(mate === null ? 'old' : 'new', mate ?? no, last - no + 1, true)) out.push(x);
      no = last + 1;
    }
    return out.join('\n');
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
    const [s, l] = [sel(), ready()];
    const sid = chosen();
    if (!s || !l || !sid || !note().trim() || sending()) return;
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
          startLine: Math.min(s.anchor, s.to),
          endLine: Math.max(s.anchor, s.to),
          side: s.side,
          code: await codeOf(l, s),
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
      <div
        class="dt-cmt"
        data-probe="diff.note"
        ref={(el) => {
          const watch = new ResizeObserver(() => setNoteHeight(el.offsetHeight));
          watch.observe(el);
          onCleanup(() => watch.disconnect());
        }}
      >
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

  const isSelected = (row: number) => {
    const r = rangeOf();
    return !!r && row >= r.from && row <= r.to;
  };
  const composerAfter = (row: number) => rangeOf()?.to === row;
  /** 줄이 통합 보기에서 있는 자리. */
  const rowOfLine = (line: DiffLine) => {
    const { rows } = ready()!;
    return (line.newNo !== undefined ? rows.rowOf('new', line.newNo) : line.oldNo !== undefined ? rows.rowOf('old', line.oldNo) : null) ?? -1;
  };
  const textOf = (line: DiffLine) =>
    line.kind === 'meta' ? NO_EOL : line.newNo !== undefined ? ready()!.lines.text('new', line.newNo) : ready()!.lines.text('old', line.oldNo!);

  const unifiedRow = (line: DiffLine, row: number) => (
    <>
      <div class={`dt-line dt-${line.kind}`} classList={{ 'dt-sel': isSelected(row) }} data-probe="diff.row">
        <b data-probe="diff.gutter" onClick={(e) => pick(line, 'old', e.shiftKey)}>
          {line.oldNo ?? ''}
        </b>
        <b data-probe="diff.gutter" onClick={(e) => pick(line, 'new', e.shiftKey)}>
          {line.newNo ?? ''}
        </b>
        <i>{line.kind === 'add' ? '+' : line.kind === 'del' ? '−' : ''}</i>
        <span class="dt-code">{textOf(line)}</span>
        <Show when={line.kind !== 'meta'}>
          {/* 메모 칸이 이 줄 아래에 열려 있으면 '−'로 늘 보이고, 누르면 닫는다. */}
          <span
            class="dt-plus"
            classList={{ 'dt-open': composerAfter(row) }}
            data-probe="diff.add"
            title={composerAfter(row) ? t('diff.cancel') : t('diff.addNote')}
            onClick={() => (composerAfter(row) ? cancel() : pick(line, line.newNo !== undefined ? 'new' : 'old', false))}
          >
            <Icon name={composerAfter(row) ? 'minus' : 'plus'} size={12} />
          </span>
        </Show>
      </div>
      <Show when={composerAfter(row)}>
        <Composer tint={line.kind} />
      </Show>
    </>
  );

  const splitRow = (left: DiffLine | null, right: DiffLine | null) => {
    const cell = (line: DiffLine | null, side: Side) => (
      <div
        class={`dt-half dt-${line ? line.kind : 'empty'}`}
        classList={{ 'dt-sel': !!line && line.kind !== 'meta' && isSelected(rowOfLine(line)) }}
        data-probe="diff.row"
      >
        <Show when={line}>
          {(l) => (
            <>
              <b data-probe="diff.gutter" onClick={(e) => pick(l(), side, e.shiftKey)}>
                {noOf(l(), side) ?? ''}
              </b>
              <i>{l().kind === 'add' ? '+' : l().kind === 'del' ? '−' : ''}</i>
              <span class="dt-code">{textOf(l())}</span>
            </>
          )}
        </Show>
      </div>
    );
    const open = () => [left, right].some((l) => l !== null && l.kind !== 'meta' && composerAfter(rowOfLine(l)));
    return (
      <>
        <div class="dt-split">
          {cell(left, 'old')}
          {cell(right, 'new')}
        </div>
        <Show when={open()}>
          <Composer split />
        </Show>
      </>
    );
  };

  const drawRow = (rows: Rows, i: number): JSX.Element => {
    const row = rows.at(i);
    if (row.kind === 'hunk')
      return (
        <div class="dt-hunk" data-probe="diff.hunk" data-hunk={row.hunk}>
          {row.header}
        </div>
      );
    if (row.kind === 'pair') return splitRow(row.left, row.right);
    if (mode() === 'unified') return unifiedRow(row.line, i);
    const { line } = row;
    return splitRow(line.side === 'new' ? null : line, line.side === 'old' ? null : line);
  };

  let list: VirtualHandle | undefined;
  const goHunk = (delta: number) => {
    const at = rowsNow()?.hunks ?? [];
    if (!at.length) return;
    const next = Math.min(at.length - 1, Math.max(0, current() + delta));
    setCurrent(next);
    list?.reveal(at[next]);
  };

  // ─── 줄의 자리 ───

  const [line, setLine] = createSignal(lineHeight());
  const onTypography = () => setLine(lineHeight());
  window.addEventListener('ergane:typography', onTypography);
  onCleanup(() => window.removeEventListener('ergane:typography', onTypography));
  const [noteHeight, setNoteHeight] = createSignal(0);
  /** 메모 칸이 열린 줄(지금 보기의 자리). */
  const noteRow = () => {
    const [r, s, l] = [rangeOf(), sel(), ready()];
    if (!r || !s || !l) return null;
    if (mode() === 'unified') return r.to;
    const row = l.rows.at(r.to);
    return row.kind === 'line' ? l.split().pairRow(row.line) : null;
  };
  const layout = createMemo(() => {
    const rows = rowsNow();
    const row = noteRow();
    return new DiffLayout(rows?.count ?? 0, rows?.hunks ?? [], line(), row === null ? null : { row, height: noteHeight() });
  });
  let scroller!: HTMLDivElement;

  const body = (): JSX.Element => {
    const l = load();
    if (l.kind === 'binary') return <div class="dt-msg">{t('diff.binary')}</div>;
    if (l.kind === 'noMemory') return <div class="dt-msg">{t('editor.noMemory')}</div>;
    if (l.kind === 'large')
      return (
        <div class="dt-msg">
          {t('diff.tooLarge')}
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
        </div>
      );
    if (l.kind === 'error') return <div class="dt-msg">{t('diff.loadFailed', [l.message])}</div>;
    if (l.kind === 'loading') return null;
    if (!l.rows.count) return <div class="dt-msg">{t('diff.noChange')}</div>;
    const rows = rowsNow()!;
    return (
      <div class="dt-file" classList={{ 'dt-many': rows.count > WHOLE }} style={{ '--dt-line': `${line()}px`, '--dt-num': `max(40px, calc(${rows.digits}ch + 12px))` }}>
        <Virtual scroller={scroller} layout={layout()} whole={rows.count <= WHOLE} ref={(h) => (list = h)}>
          {(i) => drawRow(rows, i)}
        </Virtual>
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
      <div class="dt-scroll" ref={scroller} onScroll={(e) => setScrolled(e.currentTarget.scrollTop > 0)}>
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

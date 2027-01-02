import { primaryModifier } from '../../commands/registry';
// 검색 창(목업 04): 화면 위에 뜨는 Spotlight 모양 창. 한 칸에서 세션 · 대화 · 파일 · 명령을 묶음별로 찾고, '>'로 시작하면 명령만 찾고
// '$'로 시작하면 경로로 연다(경로는 초점 워크스페이스의 기기 것이다).
// 규칙은 model.ts, 느린 두 묶음의 요청은 searcher.ts, 열기는 Panel의 open()이다.
import { For, Show, createEffect, createMemo, createSignal, on, onCleanup, onMount, untrack } from 'solid-js';
import { allCommands, runCommand } from '../../commands/registry';
import { request } from '../../core/client';
import { online } from '../../core/devices';
import { homeOf } from '../../core/home';
import { byDevice, deviceOf, LOCAL, refOf } from '../../core/ref';
import { t, tEnglish } from '../../i18n';
import { fsFind, fsFindCancel, fsList, fsRealPath, type FsEntry } from '../../panels/files/api';
import { foldName } from '../../panels/files/typedPath';
import { timeAgo } from '../../shell/sessionRows';
import { findSessionTab, openContext, openFileTab, openSessionTab, state, workspaceOfSession } from '../../state/store';
import { HostMark } from '../../ui/HostMark';
import { Icon } from '../../ui/icons';
import { onWindow, useWindow } from '../../ui/windows';
import { activePath } from '../../state/actions';
import { StatusDot } from '../../ui/dot';
import { holdOverlay, toast } from '..';
import {
  GROUPS,
  commandRows,
  splitRecent,
  conversationRows,
  fileRows,
  flatten,
  highlight,
  parseInput,
  pathRows,
  pathTarget,
  sessionRows,
  tildeDir,
  type GroupId,
  type Row,
} from './model';
import { createSearcher, type AsyncGroups } from './searcher';
import { closeSearch, noteRecentCommand, recentCommands, searchOpen, searchSeed } from './state';
import './search.css';

const DEBOUNCE_MS = 150;
const FILE_LIMIT = 30;
const SELF = 'search.open';
/** 검색 창이 목록에 넣지 않는 명령(창을 여는 명령들). */
const listed = () => allCommands().filter((c) => c.id !== 'search.commands' && c.id !== 'search.path');
const EMPTY: Record<GroupId, Row[]> = { sessions: [], conversations: [], files: [], recent: [], commands: [], path: [] };

function Hl(props: { text: string; needle: string }) {
  return (
    <For each={highlight(props.text, props.needle)}>{(p) => (p.hit ? <em>{p.text}</em> : <>{p.text}</>)}</For>
  );
}

/** 그 세션의 탭이 열려 있거나 어느 열린 워크스페이스의 목록에 있다(없으면 목록을 다시 받아 본다). */
async function sessionExists(sessionId: string): Promise<boolean> {
  return findSessionTab(sessionId) !== null || (await workspaceOfSession(sessionId)) !== null;
}

/**
 * 목록에 있던 파일을 열 경로. 그사이 없어졌으면 null이다(없는 경로를 열면 빈 '(삭제됨)' 탭이 뜬다). 친 폴더의 대소문자 · 한글 형태가
 * 디스크와 다르면 디스크의 이름으로 연다(같은 파일이 두 탭으로 열리지 않게). 링크를 지나는 경로는 그대로 둔다.
 */
async function onDisk(path: string): Promise<string | null> {
  const real = await fsRealPath(path).catch(() => null);
  if (real === null) return null;
  return foldName(real) === foldName(path) ? real : path;
}

function open(row: Row, beside: boolean): void {
  const tg = row.target;
  switch (tg.kind) {
    case 'session':
      void openSessionTab(tg.sessionId, { focus: true, beside });
      break;
    case 'context':
      openContext(tg.workspacePath, tg.doc);
      break;
    case 'file':
      openFileTab(tg.path, { beside });
      break;
    case 'command':
      noteRecentCommand(tg.id);
      void runCommand(tg.id);
      break;
  }
}

function Panel() {
  const [raw, setRaw] = createSignal(untrack(searchSeed));
  const [slow, setSlow] = createSignal<AsyncGroups>({ conversations: [], files: [] });
  /** 고른 줄의 key. 처음 줄이 생기면 첫 줄로 정하고, 그 뒤 느린 묶음의 결과가 위에 끼어도 그대로다. */
  const [selKey, setSelKey] = createSignal<string | null>(null);
  const now = Date.now();
  let input!: HTMLInputElement;
  let list: HTMLDivElement | undefined;
  const { document } = useWindow()();
  const before = document.activeElement as HTMLElement | null;

  const parsed = createMemo(() => parseInput(raw()));
  // 최근 실행한 명령(창이 뜰 때 한 번 읽는다). 명령만 찾을 때 맨 위 묶음이 되고 첫 줄이 골라져 있어 ↵로 바로 다시 실행한다.
  const recent = recentCommands();
  // 끊긴 기기의 것은 다시 붙을 때까지 뺀다.
  const workspaces = () => state.workspaces.filter((w) => online(deviceOf(w.path)));

  const searcher = createSearcher({
    debounceMs: DEBOUNCE_MS,
    onChange: setSlow,
    conversations: async (text) => {
      // 기기마다 그 기기의 워크스페이스만 물어 합친다. 원격 하나가 답하지 못하면 그 기기 것만 빠진다.
      const found = await Promise.all(
        byDevice(workspaces(), (w) => deviceOf(w.path)).map(async ([device, list]) => {
          const ids = list.flatMap((w) => (w.workspaceId ? [w.workspaceId] : []));
          if (ids.length === 0) return [];
          const r = request('search.query', { text, workspaceIds: ids }).then((x) => x.conversations);
          return device === LOCAL ? r : r.catch(() => []);
        }),
      );
      const hits = found.flat();
      if (found.length > 1) hits.sort((a, b) => b.updatedAt.localeCompare(a.updatedAt));
      return conversationRows(hits, workspaces());
    },
    files: async (text) => {
      const path = activePath(state);
      return path ? fileRows(await fsFind(path, text, FILE_LIMIT)) : [];
    },
    cancelFiles: () => void fsFindCancel(deviceOf(activePath(state))).catch(() => undefined),
  });

  createEffect(() => {
    const p = parsed();
    searcher.query(p.commandsOnly ? '' : p.text);
  });
  createEffect(on(raw, () => setSelKey(null), { defer: true }));

  // ─── 경로로 열기 ───

  /** 친 경로가 가리키는 폴더와 거를 이름. 경로는 초점 워크스페이스의 기기 것이다. 열린 워크스페이스가 없으면 쓸 수 없다. */
  const typed = createMemo(() => {
    const { path } = parsed();
    if (path === null || activePath(state) === null) return null;
    const device = deviceOf(activePath(state));
    const home = homeOf(device);
    if (home === null) return null;
    const { dir, name } = pathTarget(path, home);
    return { at: refOf(device, dir), shown: tildeDir(dir, home), name };
  });
  const typedDir = createMemo(() => typed()?.at);
  const [listing, setListing] = createSignal<{ dir: string; entries: FsEntry[] } | null>(null);
  const [reload, setReload] = createSignal(0);
  let listSeq = 0;
  createEffect(
    on([typedDir, reload], ([dir]) => {
      const mine = ++listSeq;
      if (!dir) return;
      // 늦게 온 앞 폴더의 답은 버린다. 없는 폴더는 빈 목록이다.
      const put = (entries: FsEntry[]) => mine === listSeq && setListing({ dir, entries });
      fsList(dir).then(put, () => put([]));
    }),
  );
  /** 지금 친 폴더를 다 읽었을 때의 줄. 읽는 중이면 null. */
  const found = createMemo(() => {
    const at = typed();
    const got = listing();
    return at && got?.dir === at.at ? pathRows(got.entries, at.name, at.at, at.shown) : null;
  });

  const groups = createMemo<Record<GroupId, Row[]>>(() => {
    const p = parsed();
    if (p.commandsOnly) return { ...EMPTY, ...splitRecent(commandRows(listed(), p.text, t, SELF, tEnglish), recent) };
    if (p.path !== null) return { ...EMPTY, path: found() ?? [] };
    if (p.text === '') return EMPTY;
    return {
      sessions: sessionRows(workspaces(), state.sessions, p.text),
      conversations: slow().conversations,
      files: slow().files,
      recent: [],
      commands: commandRows(listed(), p.text, t, SELF, tEnglish),
      path: [],
    };
  });
  const flat = createMemo(() => flatten(groups()));
  const indexOf = createMemo(() => new Map(flat().map((r, i) => [r.key, i])));
  const at = createMemo(() => (flat().length === 0 ? -1 : (indexOf().get(selKey() ?? '') ?? 0)));
  // 아직 안 골랐거나 고른 줄이 사라졌으면 지금의 첫 줄로 고정한다.
  createEffect(() => {
    const first = flat()[0];
    if (first && !indexOf().has(selKey() ?? '')) setSelKey(first.key);
  });

  const close = closeSearch;
  // 이 창 인스턴스가 살아 있는가. 느린 세션 조회 뒤에는 닫혔다 다시 열린 새 창이 아니라 이 창일 때만 이어 간다.
  let alive = true;
  onCleanup(() => (alive = false));
  const choose = async (row: Row, beside: boolean) => {
    if (row.target.kind === 'folder') {
      setRaw(row.target.input);
      input.focus();
      return;
    }
    if (row.group === 'path' && row.target.kind === 'file') {
      const path = await onDisk(row.target.path);
      if (!alive) return;
      if (path === null) {
        setReload((n) => n + 1);
        return;
      }
      close();
      openFileTab(path, { beside });
      return;
    }
    if (row.target.kind === 'session') {
      const found = await sessionExists(row.target.sessionId);
      if (!alive) return;
      if (!found) {
        void toast({ kind: 'warn', message: t('search.sessionNotFound') });
        return;
      }
    }
    close();
    open(row, beside);
  };

  const release = holdOverlay();
  // 닫히는 모든 길(Esc · 창 밖 · ⌘K · 항목 열기)에서 초점을 열기 전 자리로 돌린다.
  onCleanup(() => {
    release();
    searcher.dispose();
    if (before?.isConnected) before.focus({ preventScroll: true });
  });
  onMount(() => input.focus());

  const move = (step: number) => {
    const n = flat().length;
    if (n === 0) return;
    setSelKey(flat()[(at() + step + n) % n].key);
    list?.querySelector('[data-probe="search.row.on"]')?.scrollIntoView({ block: 'nearest' });
  };

  const onKey = (e: KeyboardEvent) => {
    if (e.isComposing || e.keyCode === 229) return;
    if (e.key === 'Escape') {
      e.preventDefault();
      e.stopPropagation();
      close();
    } else if (e.key === 'ArrowDown' || e.key === 'ArrowUp') {
      e.preventDefault();
      e.stopPropagation();
      move(e.key === 'ArrowDown' ? 1 : -1);
    } else if (e.key === 'Enter') {
      e.preventDefault();
      e.stopPropagation();
      const row = flat()[at()];
      if (row) choose(row, primaryModifier(e));
    }
  };
  onWindow('keydown', onKey, true);

  const ago = (iso: string) => {
    const a = timeAgo(iso, now);
    return t(`shell.time.${a.key}`, [a.n]);
  };

  const noMatch = () => found()?.length === 0;
  const typedLength = () => typed()?.name.normalize('NFC').length ?? 0;

  return (
    <div
      class="search-scrim"
      onMouseDown={(e) => {
        if (e.target === e.currentTarget) close();
      }}
    >
      <div class="spot ovf" role="dialog" aria-label={t('search.label')} data-probe="search.window">
        <div class="q" classList={{ has: flat().length > 0 || noMatch() }} data-probe="search.input">
          <Icon name="search" size={20} />
          <input
            ref={input}
            value={raw()}
            onInput={(e) => setRaw(e.currentTarget.value)}
            autocomplete="off"
            autocapitalize="off"
            spellcheck={false}
          />
        </div>
        <Show when={flat().length > 0 || noMatch()}>
          <div class="res" ref={list}>
            <Show when={noMatch()}>
              <div class="st">{t('search.group.path')}</div>
              <div class="it none" data-probe="search.noMatch">
                {t('search.noMatch')}
              </div>
            </Show>
            <For each={GROUPS}>
              {(g) => (
                <Show when={groups()[g].length > 0}>
                  <div class="st" data-probe="search.group">
                    {t(`search.group.${g}`)}
                  </div>
                  <For each={groups()[g]}>
                    {(row) => {
                      const on = () => indexOf().get(row.key) === at();
                      return (
                        <div
                          class="it"
                          classList={{ on: on() }}
                          data-probe={on() ? 'search.row.on' : 'search.row'}
                          onClick={(e) => choose(row, primaryModifier(e))}
                        >
                          <Show when={row.dot} fallback={<Icon name={row.icon} size={17} />}>
                            {(d) => <StatusDot harness={d().harness} activity={d().activity} closed={d().closed} size={17} />}
                          </Show>
                          <span class="t">
                            <b data-probe="search.row.title">
                              {/* 경로 줄은 이름 앞머리로 맞춘 것이라 앞머리만 강조한다. */}
                              <Show when={g === 'path'} fallback={<Hl text={row.title} needle={parsed().text} />}>
                                <em>{row.title.slice(0, typedLength())}</em>
                                {row.title.slice(typedLength())}
                              </Show>
                            </b>
                            <small data-probe="search.row.sub">
                              <Hl text={row.sub} needle={parsed().text} />
                            </small>
                          </span>
                          <HostMark at={row.at ?? ''} />
                          <Show when={row.when ?? row.keys ?? (g === 'path' && row.icon === 'file' && on() ? ['↵'] : undefined)}>
                            {(end) => (
                              <span class="w2" data-probe="search.row.when">
                                {row.when ? ago(row.when) : <For each={end() as string[]}>{(k) => <kbd>{k}</kbd>}</For>}
                              </span>
                            )}
                          </Show>
                        </div>
                      );
                    }}
                  </For>
                </Show>
              )}
            </For>
          </div>
        </Show>
      </div>
    </div>
  );
}

export function SearchWindow() {
  return (
    <Show when={searchOpen()}>
      <Panel />
    </Show>
  );
}

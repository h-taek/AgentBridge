// 검색 창(목업 04): 화면 위에 뜨는 Spotlight 모양 창. 한 칸에서 세션 · 대화 · 파일 · 명령을 묶음별로 찾고 '>'로 시작하면 명령만 찾는다.
// 규칙은 model.ts, 느린 두 묶음의 요청은 searcher.ts, 열기는 Panel의 open()이다.
import { For, Show, createEffect, createMemo, createSignal, on, onCleanup, onMount } from 'solid-js';
import { allCommands, runCommand } from '../../commands/registry';
import { request } from '../../core/client';
import { t } from '../../i18n';
import { fsFind } from '../../panels/files/api';
import { timeAgo } from '../../shell/sessionRows';
import { openContext, openFileTab, openSessionTab, state } from '../../state/store';
import { Icon } from '../../ui/icons';
import { StatusDot } from '../../ui/dot';
import { holdOverlay } from '..';
import {
  GROUPS,
  commandRows,
  conversationRows,
  fileRows,
  flatten,
  highlight,
  parseInput,
  sessionRows,
  type GroupId,
  type Row,
} from './model';
import { createSearcher, type AsyncGroups } from './searcher';
import { closeSearch, searchOpen } from './state';
import './search.css';

const DEBOUNCE_MS = 150;
const FILE_LIMIT = 30;
const SELF = 'search.open';
const EMPTY: Record<GroupId, Row[]> = { sessions: [], conversations: [], files: [], commands: [] };

function Hl(props: { text: string; needle: string }) {
  return (
    <For each={highlight(props.text, props.needle)}>{(p) => (p.hit ? <em>{p.text}</em> : <>{p.text}</>)}</For>
  );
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
      void runCommand(tg.id);
      break;
  }
}

function Panel() {
  const [raw, setRaw] = createSignal('');
  const [slow, setSlow] = createSignal<AsyncGroups>({ conversations: [], files: [] });
  const [sel, setSel] = createSignal(0);
  const now = Date.now();
  let input!: HTMLInputElement;
  let list: HTMLDivElement | undefined;
  const before = document.activeElement as HTMLElement | null;

  const parsed = createMemo(() => parseInput(raw()));
  const workspaces = () => state.workspaces;

  const searcher = createSearcher({
    debounceMs: DEBOUNCE_MS,
    onChange: setSlow,
    conversations: async (text) => {
      const ids = workspaces().flatMap((w) => (w.workspaceId ? [w.workspaceId] : []));
      if (ids.length === 0) return [];
      const r = await request('search.query', { text, workspaceIds: ids });
      return conversationRows(r.conversations, workspaces());
    },
    files: async (text) => {
      const path = state.focusPath;
      return path ? fileRows(await fsFind(path, text, FILE_LIMIT)) : [];
    },
  });

  createEffect(() => {
    const p = parsed();
    searcher.query(p.commandsOnly ? '' : p.text);
  });
  createEffect(on(raw, () => setSel(0), { defer: true }));

  const groups = createMemo<Record<GroupId, Row[]>>(() => {
    const p = parsed();
    if (p.commandsOnly) return { ...EMPTY, commands: commandRows(allCommands(), p.text, t, SELF) };
    if (p.text === '') return EMPTY;
    return {
      sessions: sessionRows(workspaces(), state.sessions, p.text),
      conversations: slow().conversations,
      files: slow().files,
      commands: commandRows(allCommands(), p.text, t, SELF),
    };
  });
  const flat = createMemo(() => flatten(groups()));
  const at = createMemo(() => Math.min(sel(), flat().length - 1));
  const indexOf = createMemo(() => new Map(flat().map((r, i) => [r.key, i])));

  const close = () => {
    closeSearch();
    if (before?.isConnected) before.focus({ preventScroll: true });
  };
  const choose = (row: Row, beside: boolean) => {
    close();
    open(row, beside);
  };

  const release = holdOverlay();
  onCleanup(() => {
    release();
    searcher.dispose();
  });
  onMount(() => input.focus());

  const move = (step: number) => {
    const n = flat().length;
    if (n === 0) return;
    setSel((at() + step + n) % n);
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
      if (row) choose(row, e.metaKey);
    }
  };
  window.addEventListener('keydown', onKey, true);
  onCleanup(() => window.removeEventListener('keydown', onKey, true));

  const ago = (iso: string) => {
    const a = timeAgo(iso, now);
    return t(`shell.time.${a.key}`, [a.n]);
  };

  return (
    <div
      class="search-scrim"
      onMouseDown={(e) => {
        if (e.target === e.currentTarget) close();
      }}
    >
      <div class="spot" role="dialog" aria-label={t('search.label')} data-probe="search.window">
        <div class="q" classList={{ has: flat().length > 0 }} data-probe="search.input">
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
        <Show when={flat().length > 0}>
          <div class="res" ref={list}>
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
                          onClick={(e) => choose(row, e.metaKey)}
                        >
                          <Show when={row.dot} fallback={<Icon name={row.icon} size={17} />}>
                            {(d) => <StatusDot harness={d().harness} activity={d().activity} closed={d().closed} size={17} />}
                          </Show>
                          <span class="t">
                            <b data-probe="search.row.title">
                              <Hl text={row.title} needle={parsed().text} />
                            </b>
                            <small data-probe="search.row.sub">
                              <Hl text={row.sub} needle={parsed().text} />
                            </small>
                          </span>
                          <Show when={row.when ?? row.keys}>
                            <span class="w2" data-probe="search.row.when">
                              {row.when ? ago(row.when) : <For each={row.keys}>{(k) => <kbd>{k}</kbd>}</For>}
                            </span>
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

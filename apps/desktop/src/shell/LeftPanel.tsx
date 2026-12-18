// 왼쪽 패널(spec/02 6.1절, 목업 01 .side): 윗단 메뉴 넷, 아랫단 워크스페이스별 세션 목록, 맨 아래 사용량·새로고침·설정 톱니.
// 묶음은 워크스페이스 경로로, 줄은 세션 id로 유지한다(목록이 새로 와도 접힘·펼침·이름 고치기가 남는다).
// 키보드: 묶음 머리·세션 줄·서브 수는 Tab으로 닿고 Enter/Space로 연다. ↑↓로 줄 사이를 옮기고 Shift+F10·메뉴 키로 우클릭 메뉴.
import { For, Show, createMemo, createSignal, onCleanup } from 'solid-js';
import type { Harness, SessionListItem } from '@agentbridge/ui/protocol';
import { conn, request } from '../core/client';
import { runCommand } from '../commands/registry';
import { t } from '../i18n';
import { confirm, openMenu, toast } from '../overlays';
import { findSessionTab, listedEntry } from '../state/actions';
import { forgetWorkspace, openContext, openNewSession, openSessionTab, openWorkspace, refreshSessions, resizeLeft, setCenter, setLeft, startSession, state, errorText } from '../state/store';
import { catalog, isMissing, refreshInstall } from '../screens/new-session/catalog';
import { HARNESSES, HARNESS_NAME } from '../screens/new-session/model';
import { requestCloseWorkspaces } from './actions';
import { Chevron } from '../ui/chevron';
import { StatusDot } from '../ui/dot';
import { Icon } from '../ui/icons';
import { buildRows, timeAgo, toEntries, type Row, type SessionEntry } from './sessionRows';
import { dragWithPointer } from './drag';
import { UsageStrip } from './UsageStrip';

/** 1분마다 다시 그려 지난 시간 표시를 맞춘다. */
function useNow() {
  const [now, setNow] = createSignal(Date.now());
  const timer = setInterval(() => setNow(Date.now()), 60_000);
  onCleanup(() => clearInterval(timer));
  return now;
}

const samePaths = (a: string[], b: string[]) => a.length === b.length && a.every((p, i) => p === b[i]);

/** 목록 안 키보드 이동: ↑↓로 앞뒤 줄·머리에 초점을 옮긴다. */
function moveFocus(from: HTMLElement, step: 1 | -1): void {
  const list = from.closest('.list');
  if (!list) return;
  const items = [...list.querySelectorAll<HTMLElement>('[data-nav]')];
  items[items.indexOf(from) + step]?.focus();
}

/** Shift+F10·메뉴 키. */
const isMenuKey = (e: KeyboardEvent) => e.key === 'ContextMenu' || (e.key === 'F10' && e.shiftKey);

export function LeftPanel() {
  const focused = () => state.workspaces.find((w) => w.path === state.focusPath);
  const loading = () => conn().state === 'connecting' || conn().state === 'waiting-replace';
  // 왼쪽 목록은 윗단 탭과 따로다: 탭만 닫은 워크스페이스도 남는다(state.listed).
  const paths = createMemo(() => [...state.listed], undefined, { equals: samePaths });
  // 오른쪽 가장자리를 끌어 폭을 바꾼다(VS Code 사이드바처럼, 264~480).
  const startResize = (e: PointerEvent) => {
    const start = e.clientX;
    const width = state.left.width;
    dragWithPointer(e, (ev) => resizeLeft(width + (ev.clientX - start)));
  };
  return (
    <aside class="side" style={{ width: `${state.left.width}px` }} data-probe="shell.left">
      <div class="resize" onPointerDown={startResize} />
      <div class="stop" data-tauri-drag-region>
        <span class="lights" data-tauri-drag-region />
        <button type="button" class="ib" title={t('shell.left.toggle')} onClick={() => setLeft({ open: false })}>
          <Icon name="sidebar" />
        </button>
      </div>
      <nav class="menu">
        <MenuItem icon="plus" label={t('shell.left.newSession')} keys="⌘N" on={state.center === 'new-session'} run={() => openNewSession()} />
        <MenuItem icon="search" label={t('shell.left.search')} keys="⌘K" run={() => void runCommand('search.open')} />
        <MenuItem
          icon="book"
          label={t('shell.left.context')}
          on={state.center === 'context'}
          run={() => (focused() ? openContext(focused()!.path) : setCenter('context'))}
        />
        <MenuItem icon="memory" label={t('shell.left.memory')} on={state.center === 'memory'} run={() => setCenter('memory')} />
      </nav>
      <div class="list" data-probe="shell.left.list">
        <Show
          when={!loading()}
          fallback={
            <div class="loading" role="status" aria-label={t('shell.left.loading')}>
              <svg width="16" height="16" viewBox="0 0 16 16" aria-hidden="true">
                <path d="M8 2 A6 6 0 1 1 2 8" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" />
              </svg>
            </div>
          }
        >
          <For each={paths()}>{(path) => <WorkspaceSessions path={path} />}</For>
        </Show>
      </div>
      <div class="sfoot" data-probe="shell.left.foot">
        <UsageStrip />
        <span class="sp" />
        <button type="button" class="ib refresh" title={t('shell.left.refresh')} data-probe="shell.left.refresh" onClick={() => void runCommand('shell.refresh')}>
          <Icon name="reload" />
        </button>
        <button type="button" class="ib" title={t('shell.left.settings')} onClick={() => setCenter('settings')}>
          <Icon name="gear" />
        </button>
      </div>
    </aside>
  );
}

function MenuItem(props: { icon: string; label: string; keys?: string; on?: boolean; run: () => void }) {
  return (
    <button type="button" class="mi" classList={{ on: !!props.on }} data-probe="shell.left.menu" onClick={() => props.run()}>
      <Icon name={props.icon} size={18} />
      {props.label}
      <Show when={props.keys}>
        <span class="r">{props.keys}</span>
      </Show>
    </button>
  );
}

const rowKey = (r: Row) => (r.type === 'more' ? 'more' : `${r.type}:${r.entry.sessionId}`);

function WorkspaceSessions(props: { path: string }) {
  const now = useNow();
  const title = () => listedEntry(state, props.path)?.title ?? '';
  // 윗단 탭이 닫혀 있다(목록에만 남은 워크스페이스).
  const closed = () => !state.workspaces.some((w) => w.path === props.path);
  // '+': 새 세션 화면으로 가지 않고 하니스를 고르는 메뉴를 띄워, 고르면 이 워크스페이스에 세션 탭을 바로 연다(첫 글 없이).
  const addSession = async (button: HTMLElement) => {
    if (Object.keys(catalog().install).length === 0) await refreshInstall();
    const picked = await openMenu(
      button.getBoundingClientRect(),
      HARNESSES.map((h) => ({
        id: h,
        label: isMissing(h) ? `${HARNESS_NAME[h]} · ${t('newSession.harness.missing')}` : HARNESS_NAME[h],
        dot: { harness: h, activity: 'idle' as const },
        disabled: isMissing(h),
      })),
      { probe: 'overlay.left-add-session', returnFocus: button },
    );
    if (picked) startSession(props.path, { harness: picked as Harness, prompt: '' });
  };
  const headMenu = async (anchor: DOMRect) => {
    const picked = await openMenu(
      anchor,
      [
        ...(closed() ? [{ id: 'open', label: t('shell.left.openTab') }, { separator: true as const }] : []),
        { id: 'remove', label: t('shell.left.removeFromList') },
      ],
      { probe: 'overlay.rc-ws-head' },
    );
    if (picked === 'open') openWorkspace(props.path);
    else if (picked === 'remove') {
      // 탭이 열려 있으면 탭 닫기 확인(돌던 세션·저장 안 한 파일)을 먼저 거친다.
      if (closed() || (await requestCloseWorkspaces([props.path]))) forgetWorkspace(props.path);
    }
  };
  // 접었다 다시 펴면 처음 모양(메인 6개 + '더 보기', 서브 접힘)으로 돌아간다.
  const [open, setOpen] = createSignal(true);
  const [showAll, setShowAll] = createSignal(false);
  const [expanded, setExpanded] = createSignal<ReadonlySet<string>>(new Set());
  // 이름 고치기: 고치는 세션과 입력 중인 글. 목록 응답과 따로 쥔다.
  const [renaming, setRenaming] = createSignal<{ id: string; text: string } | null>(null);
  const items = (): SessionListItem[] => state.sessions[props.path] ?? [];
  const entries = createMemo(() => toEntries(items()));
  const rows = createMemo(() => buildRows(entries(), showAll(), expanded()));
  // 이름을 고치는 동안에는 보이는 줄의 순서·자리를 통째로 얼린다(목록에서 빠진 줄도 마지막 모양으로 자리를 지키고, 새 줄은
  // 붙이지 않는다). 줄 내용(상태 점·시간)은 목록에 남아 있으면 최신을 쓴다. 편집이 끝나면 최신 목록을 보인다.
  const [frozen, setFrozen] = createSignal<{ id: string; keys: string[]; rows: Map<string, Row> } | null>(null);
  const byKey = createMemo(() => {
    const live = new Map(rows().map((r) => [rowKey(r), r]));
    const f = frozen();
    if (!f) return live;
    return new Map(f.keys.map((k) => [k, live.get(k) ?? f.rows.get(k)!]));
  });
  const keys = createMemo(() => frozen()?.keys ?? rows().map(rowKey), undefined, { equals: samePaths });
  const rename = (r: { id: string; text: string } | null) => {
    if (r && frozen()?.id !== r.id) setFrozen({ id: r.id, keys: keys(), rows: new Map(byKey()) });
    if (!r) setFrozen(null);
    setRenaming(r);
  };
  const toggle = () => {
    const next = !open();
    setOpen(next);
    if (next) {
      setShowAll(false);
      setExpanded(new Set<string>());
    }
  };
  const toggleSubs = (id: string) => {
    const next = new Set(expanded());
    if (next.has(id)) next.delete(id);
    else next.add(id);
    setExpanded(next);
  };
  return (
    <>
      <div
        class="wh"
        classList={{ shown: open(), closed: closed() }}
        role="button"
        tabindex={0}
        aria-expanded={open()}
        data-nav
        data-probe="shell.left.ws-head"
        // Finder처럼 꺾쇠는 접고 펴고, 그 밖(이름·빈 곳)을 누르면 워크스페이스를 연다(탭바가 없는 화면에서도 바로 간다).
        onClick={(e) => {
          const at = e.target as Element;
          if (at.closest('.add')) return;
          if (at.closest('.tw')) toggle();
          else openWorkspace(props.path);
        }}
        onContextMenu={(e) => {
          e.preventDefault();
          void headMenu(new DOMRect(e.clientX, e.clientY, 0, 0));
        }}
        onKeyDown={(e) => {
          if (e.target !== e.currentTarget) return;
          if (isMenuKey(e)) {
            e.preventDefault();
            void headMenu(e.currentTarget.getBoundingClientRect());
          } else if (e.key === 'Enter') {
            e.preventDefault();
            openWorkspace(props.path);
          } else if (e.key === ' ' || (e.key === 'ArrowRight' && !open()) || (e.key === 'ArrowLeft' && open())) {
            e.preventDefault();
            toggle();
          } else if (e.key === 'ArrowDown' || e.key === 'ArrowUp') {
            e.preventDefault();
            moveFocus(e.currentTarget, e.key === 'ArrowDown' ? 1 : -1);
          }
        }}
      >
        <span class="tw" data-probe="shell.left.ws-toggle">
          <Chevron dir={open() ? 'down' : 'right'} kind="toggle" />
        </span>
        <span class="name">{title()}</span>
        <span class="sp" />
        <button type="button" class="add" title={t('shell.left.addSession')} onClick={(e) => void addSession(e.currentTarget)}>
          <Icon name="plus" size={13} />
        </button>
      </div>
      <Show when={open()}>
        <For each={keys()}>
          {(key) => (
            <Show when={byKey().get(key)}>
              {(row) => (
                <SessionRow
                  row={row()}
                  now={now()}
                  renaming={renaming()}
                  setRenaming={rename}
                  onMore={() => setShowAll(true)}
                  onSubs={toggleSubs}
                  workspacePath={props.path}
                  entries={entries()}
                />
              )}
            </Show>
          )}
        </For>
      </Show>
    </>
  );
}

interface RowProps {
  now: number;
  renaming: { id: string; text: string } | null;
  setRenaming: (r: { id: string; text: string } | null) => void;
  onMore: () => void;
  onSubs: (id: string) => void;
  workspacePath: string;
  entries: SessionEntry[];
}

function SessionRow(props: RowProps & { row: Row }) {
  return (
    <Show
      when={props.row.type !== 'more' && (props.row as Exclude<Row, { type: 'more' }>)}
      fallback={
        <button
          type="button"
          class="row morer"
          data-nav
          data-probe="shell.left.more"
          onClick={() => props.onMore()}
          onKeyDown={(e) => {
            if (e.key === 'ArrowDown' || e.key === 'ArrowUp') {
              e.preventDefault();
              moveFocus(e.currentTarget, e.key === 'ArrowDown' ? 1 : -1);
            }
          }}
        >
          {t('shell.left.more')}
        </button>
      }
    >
      {(row) => <EntryRow {...props} row={row()} />}
    </Show>
  );
}

function EntryRow(props: RowProps & { row: Exclude<Row, { type: 'more' }> }) {
  const e = () => props.row.entry;
  const subCount = () => (props.row.type === 'main' ? props.row.subCount : 0);
  const selected = () => {
    const place = findSessionTab(state, e().sessionId);
    if (!place || state.center !== 'tabs' || state.focusPath !== place.path) return false;
    const w = state.workspaces.find((x) => x.path === place.path)!;
    return w.focusGroupId === place.groupId && w.groups[place.groupId].activeTabId === place.tab.id;
  };
  const ago = () => {
    const a = timeAgo(e().lastActiveAt, props.now);
    return t(`shell.time.${a.key}`, [a.n]);
  };
  const showMenu = async (anchor: DOMRect) => {
    const entry = e();
    const picked = await openMenu(
      anchor,
      [
        { id: 'rename', label: t('shell.session.rename') },
        { separator: true },
        { id: 'delete', label: t('shell.session.delete') },
      ],
      { probe: 'overlay.rc-row' },
    );
    if (picked === 'rename') props.setRenaming({ id: entry.sessionId, text: entry.name });
    if (picked === 'delete') await deleteSession(entry, props.entries, props.workspacePath);
  };
  const editing = () => (props.renaming?.id === e().sessionId ? props.renaming : null);
  return (
    <div
      class="row"
      classList={{ child: props.row.type === 'sub', closed: !e().open, sel: selected() }}
      role="button"
      tabindex={0}
      data-nav
      data-probe="shell.left.session"
      data-session={e().sessionId}
      onClick={() => void openSessionTab(e().sessionId, { focus: true })}
      onContextMenu={(ev) => {
        ev.preventDefault();
        void showMenu(new DOMRect(ev.clientX, ev.clientY, 0, 0));
      }}
      onKeyDown={(ev) => {
        if (ev.target !== ev.currentTarget) return;
        if (ev.key === 'Enter' || ev.key === ' ') {
          ev.preventDefault();
          void openSessionTab(e().sessionId, { focus: true });
        } else if (ev.key === 'ArrowDown' || ev.key === 'ArrowUp') {
          ev.preventDefault();
          moveFocus(ev.currentTarget, ev.key === 'ArrowDown' ? 1 : -1);
        } else if (isMenuKey(ev)) {
          ev.preventDefault();
          void showMenu(ev.currentTarget.getBoundingClientRect());
        }
      }}
    >
      <StatusDot harness={e().harness} activity={props.row.activity} closed={!e().open} />
      <Show when={editing()} fallback={<span class="nm">{e().name}</span>}>
        {(edit) => (
          <RenameInput
            entry={e()}
            text={edit().text}
            onText={(text) => props.setRenaming({ id: e().sessionId, text })}
            done={() => props.setRenaming(null)}
            workspacePath={props.workspacePath}
          />
        )}
      </Show>
      <span class="r">
        <Show when={subCount() > 0}>
          <button
            type="button"
            class="subn"
            data-probe="shell.left.subcount"
            aria-expanded={false}
            title={t('shell.left.subCount', [subCount()])}
            onClick={(ev) => {
              ev.stopPropagation();
              props.onSubs(e().sessionId);
            }}
            onKeyDown={(ev) => ev.stopPropagation()}
          >
            {subCount()}
          </button>
        </Show>
        {ago()}
      </span>
    </div>
  );
}

function RenameInput(props: { entry: SessionEntry; text: string; onText: (t: string) => void; done: () => void; workspacePath: string }) {
  let input!: HTMLInputElement;
  let finished = false;
  const commit = async () => {
    if (finished) return;
    finished = true;
    const title = input.value.trim();
    props.done();
    if (!title || title === props.entry.name) return;
    try {
      await request('session.rename', { sessionId: props.entry.sessionId, title });
      void refreshSessions(props.workspacePath);
    } catch (err) {
      void toast({ kind: 'error', message: t('shell.session.renameFailed', [errorText(err)]) });
    }
  };
  queueMicrotask(() => {
    input.focus();
    input.select();
  });
  return (
    <input
      ref={input}
      class="rename"
      value={props.text}
      onInput={(ev) => props.onText(ev.currentTarget.value)}
      onClick={(ev) => ev.stopPropagation()}
      onKeyDown={(ev) => {
        ev.stopPropagation();
        if (ev.key === 'Enter' && !ev.isComposing) void commit();
        if (ev.key === 'Escape') {
          finished = true;
          props.done();
        }
      }}
      onBlur={() => void commit()}
    />
  );
}

/** 세션 삭제: 확인 창(spec/02 2.1절) 뒤 session.delete. 실패하면 세션은 그대로 두고 사유를 알린다. */
async function deleteSession(e: SessionEntry, all: SessionEntry[], workspacePath: string): Promise<void> {
  const subs = all.filter((x) => x.parentSessionId === e.sessionId && x.sessionId !== e.sessionId);
  const title =
    subs.length === 0
      ? t('shell.session.deleteTitle', [e.name])
      : subs.length === 1
        ? t('shell.session.deleteTitleSub', [e.name, subs[0].name])
        : t('shell.session.deleteTitleSubs', [e.name, subs.length, subs.map((s) => s.name).join(', ')]);
  const choice = await confirm({
    title,
    body: t('shell.session.deleteBody'),
    actions: [
      { id: 'cancel', label: t('shell.common.cancel') },
      { id: 'delete', label: t('shell.common.delete'), primary: true },
    ],
  });
  if (choice !== 'delete') return;
  try {
    await request('session.delete', { sessionId: e.sessionId });
  } catch (err) {
    void toast({ kind: 'error', message: t('shell.session.deleteFailed', [errorText(err)]) });
  }
  void refreshSessions(workspacePath);
}

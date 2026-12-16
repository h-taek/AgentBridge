// 왼쪽 패널(spec/02 6.1절, 목업 01 .side): 윗단 메뉴 넷, 아랫단 워크스페이스별 세션 목록, 맨 아래 사용량과 설정 톱니.
import { For, Show, createMemo, createSignal, onCleanup } from 'solid-js';
import type { SessionListItem } from '@agentbridge/ui/protocol';
import { conn, request } from '../core/client';
import { runCommand } from '../commands/registry';
import { t } from '../i18n';
import { confirm, openMenu, toast } from '../overlays';
import { findSessionTab } from '../state/actions';
import { openContext, openNewSession, openSessionTab, refreshSessions, setCenter, setLeft, state, errorText } from '../state/store';
import { Chevron } from '../ui/chevron';
import { StatusDot } from '../ui/dot';
import { Icon } from '../ui/icons';
import { buildRows, timeAgo, toEntries, type Row, type SessionEntry } from './sessionRows';
import { UsageStrip } from './UsageStrip';

/** 1분마다 다시 그려 지난 시간 표시를 맞춘다. */
function useNow() {
  const [now, setNow] = createSignal(Date.now());
  const timer = setInterval(() => setNow(Date.now()), 60_000);
  onCleanup(() => clearInterval(timer));
  return now;
}

export function LeftPanel() {
  const focused = () => state.workspaces.find((w) => w.path === state.focusPath);
  const loading = () => conn().state === 'connecting' || conn().state === 'waiting-replace';
  return (
    <aside class="side" data-probe="shell.left">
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
          <For each={state.workspaces}>{(w) => <WorkspaceSessions path={w.path} title={w.title} />}</For>
        </Show>
      </div>
      <div class="sfoot" data-probe="shell.left.foot">
        <UsageStrip />
        <span class="sp" />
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

function WorkspaceSessions(props: { path: string; title: string }) {
  const now = useNow();
  // 접었다 다시 펴면 처음 모양(메인 6개 + '더 보기', 서브 접힘)으로 돌아간다.
  const [open, setOpen] = createSignal(true);
  const [showAll, setShowAll] = createSignal(false);
  const [expanded, setExpanded] = createSignal<ReadonlySet<string>>(new Set());
  const [renaming, setRenaming] = createSignal<string | null>(null);
  const items = (): SessionListItem[] => state.sessions[props.path] ?? [];
  const entries = createMemo(() => toEntries(items()));
  const rows = createMemo(() => buildRows(entries(), showAll(), expanded()));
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
        classList={{ shown: open() }}
        role="button"
        data-probe="shell.left.ws-head"
        onClick={(e) => {
          if (!(e.target as Element).closest('.add')) toggle();
        }}
      >
        <Chevron dir={open() ? 'down' : 'right'} kind="toggle" />
        <span class="name">{props.title}</span>
        <span class="sp" />
        <button type="button" class="add" title={t('shell.left.addSession')} onClick={() => openNewSession({ workspacePath: props.path })}>
          <Icon name="plus" size={13} />
        </button>
      </div>
      <Show when={open()}>
        <For each={rows()}>
          {(row) => (
            <SessionRow
              row={row}
              now={now()}
              renaming={renaming()}
              setRenaming={setRenaming}
              onMore={() => setShowAll(true)}
              onSubs={toggleSubs}
              workspacePath={props.path}
              entries={entries()}
            />
          )}
        </For>
      </Show>
    </>
  );
}

interface RowProps {
  now: number;
  renaming: string | null;
  setRenaming: (id: string | null) => void;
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
        <button type="button" class="row morer" data-probe="shell.left.more" onClick={() => props.onMore()}>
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
  const onContext = async (ev: MouseEvent) => {
    ev.preventDefault();
    const entry = e();
    const picked = await openMenu(new DOMRect(ev.clientX, ev.clientY, 0, 0), [
      { id: 'rename', label: t('shell.session.rename') },
      { separator: true },
      { id: 'delete', label: t('shell.session.delete') },
    ]);
    if (picked === 'rename') props.setRenaming(entry.sessionId);
    if (picked === 'delete') await deleteSession(entry, props.entries, props.workspacePath);
  };
  return (
    <div
      class="row"
      classList={{ child: props.row.type === 'sub', closed: !e().open, sel: selected() }}
      role="button"
      data-probe="shell.left.session"
      data-session={e().sessionId}
      onClick={() => void openSessionTab(e().sessionId, { focus: true })}
      onContextMenu={(ev) => void onContext(ev)}
    >
      <StatusDot harness={e().harness} activity={props.row.activity} closed={!e().open} />
      <Show when={props.renaming === e().sessionId} fallback={<span class="nm">{e().name}</span>}>
        <RenameInput entry={e()} done={() => props.setRenaming(null)} workspacePath={props.workspacePath} />
      </Show>
      <span class="r">
        <Show when={subCount() > 0}>
          <span
            class="subn"
            data-probe="shell.left.subcount"
            title={t('shell.left.subCount', [subCount()])}
            onClick={(ev) => {
              ev.stopPropagation();
              props.onSubs(e().sessionId);
            }}
          >
            {subCount()}
          </span>
        </Show>
        {ago()}
      </span>
    </div>
  );
}

function RenameInput(props: { entry: SessionEntry; done: () => void; workspacePath: string }) {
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
      value={props.entry.name}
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

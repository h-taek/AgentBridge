import { commandKeyLabel } from '../commands/registry';
// 왼쪽 패널(spec/02 6.1절, 목업 01 .side): 윗단 메뉴 넷, 아랫단 워크스페이스별 세션 목록과 그 아래 '최근' 묶음(모든 워크스페이스의
// 최근 세션), 맨 아래 사용량·새로고침·설정 톱니.
// 묶음은 워크스페이스 경로로, 줄은 세션 id로 유지한다(목록이 새로 와도 접힘·펼침·이름 고치기가 남는다).
// 키보드: 묶음 머리·세션 줄·서브 수는 Tab으로 닿고 Enter/Space로 연다. ↑↓로 줄 사이를 옮기고 Shift+F10·메뉴 키로 우클릭 메뉴.
import { For, Show, createMemo, createSignal, onCleanup } from 'solid-js';
import type { Harness, SessionListItem } from '@ergane/ui/protocol';
import { conn, request } from '../core/client';
import { isNoFolder, workspaceName } from './scratchpad';
import { runCommand } from '../commands/registry';
import { t } from '../i18n';
import { confirm, openMenu, toast } from '../overlays';
import { findSessionTab, listedEntry, sessionTitle } from '../state/actions';
import { forgetWorkspace, openContext, openNewSession, openSessionTab, openWorkspace, refreshSessions, resizeLeft, setCenter, setLeft, startSession, state, errorText } from '../state/store';
import { catalog, isMissing, refreshInstall } from '../screens/new-session/catalog';
import { HARNESSES, harnessName } from '../screens/new-session/model';
import { collectDiscardLines, confirmClosing, openWorkspaceMenu, projectTabs, settleBeforeClose } from './actions';
import { online } from '../core/devices';
import { deviceOf } from '../core/ref';
import { coordinatorEnabled, graphEnabled } from '../core/switches';
import { HostMark } from '../ui/HostMark';
import { Chevron } from '../ui/chevron';
import { StatusDot } from '../ui/dot';
import { Icon } from '../ui/icons';
import { SUB_MORE, buildRows, byRecentUse, recentSessions, subsBelow, timeAgo, toEntries, type Row, type SessionEntry } from './sessionRows';
import { dragWithPointer } from './drag';
import { UsageStrip } from './UsageStrip';

/** 1분마다 다시 그려 지난 시간 표시를 맞춘다. */
function useNow() {
  const [now, setNow] = createSignal(Date.now());
  const timer = setInterval(() => setNow(Date.now()), 60_000);
  onCleanup(() => clearInterval(timer));
  return now;
}

/** 마지막 활동부터 지난 시간 문구('3분 전'). */
function agoText(iso: string, now: number): string {
  const a = timeAgo(iso, now);
  return t(`shell.time.${a.key}`, [a.n]);
}

/** '프로젝트' 묶음에 처음 보이는 프로젝트 수와 '더 보기'로 더 여는 수. */
export const PROJECTS_FIRST = 5;
export const PROJECTS_MORE = 10;
/** '최근' 묶음에 처음 보이는 세션 수와 '더 보기'로 더 여는 수. */
export const RECENT_FIRST = 8;
export const RECENT_MORE = 10;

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
  const loading = () => ['connecting', 'waiting-replace', 'old-windows'].includes(conn().state);
  // 왼쪽 목록은 윗단 탭과 따로다: 탭만 닫은 워크스페이스도 남는다(state.listed). 최근에 쓴 것(연 때·세션 대화)부터 놓는다.
  // '폴더 없음' 워크스페이스는 '최근' 묶음에만 보인다(spec/02 2.9절). core 등록 목록(state.listed)에는 남는다.
  const paths = createMemo(
    () => byRecentUse(state.listed.filter((p) => !isNoFolder(p)), state.opened, (p) => toEntries(state.sessions[p] ?? [])),
    undefined,
    { equals: samePaths },
  );
  // '프로젝트' 묶음은 처음 PROJECTS_FIRST개만 보이고 '더 보기'마다 PROJECTS_MORE개씩 더 연다(앱을 다시 열면 처음 수).
  const [projectLimit, setProjectLimit] = createSignal(PROJECTS_FIRST);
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
        <MenuItem icon="plus" label={t('shell.left.newSession')} keys={commandKeyLabel('shell.newSession')} on={state.center === 'new-session'} run={() => openNewSession()} />
        <MenuItem icon="search" label={t('shell.left.search')} keys={commandKeyLabel('search.open')} run={() => void runCommand('search.open')} />
        <MenuItem
          icon="book"
          label={t('shell.left.context')}
          on={state.center === 'context'}
          run={() => (focused() ? openContext(focused()!.path) : setCenter('context'))}
        />
        <MenuItem icon="memory" label={t('shell.left.memory')} on={state.center === 'memory'} run={() => setCenter('memory')} />
        <Show when={graphEnabled(deviceOf(state.focusPath))}>
          <MenuItem icon="graph" label={t('shell.left.graph')} on={state.center === 'graph'} run={() => setCenter('graph')} />
        </Show>
        <MenuItem icon="clip" label={t('shell.left.attachments')} on={state.center === 'attachments'} run={() => setCenter('attachments')} />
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
          <GroupHead
            label={t('shell.left.projects')}
            open={state.left.listOpen}
            probe="shell.left.projects-toggle"
            toggle={() => {
              // 닫았다 열면 '더 보기'로 펼쳤던 프로젝트는 다시 가려진다.
              setProjectLimit(PROJECTS_FIRST);
              setLeft({ listOpen: !state.left.listOpen });
            }}
            add={{ title: t('shell.left.openFolder'), probe: 'shell.left.open-folder', run: (button) => void openWorkspaceMenu(button) }}
          />
          <Show when={state.left.listOpen}>
            <For each={paths().slice(0, projectLimit())}>{(path) => <WorkspaceSessions path={path} />}</For>
            <Show when={paths().length > projectLimit()}>
              <button
                type="button"
                class="row morer proj"
                data-probe="shell.left.more-projects"
                onClick={() => setProjectLimit(projectLimit() + PROJECTS_MORE)}
              >
                {t('shell.left.more')}
              </button>
            </Show>
          </Show>
          <Recent />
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

/** 묶음 머리('프로젝트' · '최근'): 누르면 아래 목록을 접고 편다. */
function GroupHead(props: {
  label: string;
  open: boolean;
  probe: string;
  toggle: () => void;
  class?: string;
  /** 머리 오른쪽 '+'(프로젝트: 폴더 열기, 최근: 새 세션). */
  add?: { title: string; probe: string; run: (button: HTMLElement) => void };
}) {
  return (
    <div
      class={`wh ghead ${props.class ?? ''}`}
      classList={{ shown: props.open }}
      role="button"
      tabindex={0}
      aria-expanded={props.open}
      data-nav
      data-probe={props.probe}
      onClick={(e) => {
        if (!(e.target as Element).closest('.add')) props.toggle();
      }}
      onKeyDown={(e) => {
        if (e.target !== e.currentTarget) return;
        if (e.key === 'Enter' || e.key === ' ') {
          e.preventDefault();
          props.toggle();
        } else if (e.key === 'ArrowDown' || e.key === 'ArrowUp') {
          e.preventDefault();
          moveFocus(e.currentTarget, e.key === 'ArrowDown' ? 1 : -1);
        }
      }}
    >
      <span class="name">{props.label}</span>
      <Chevron dir={props.open ? 'down' : 'right'} kind="toggle" />
      <Show when={props.add}>
        {(a) => (
          <>
            <span class="sp" />
            <button type="button" class="add" title={a().title} data-probe={a().probe} onClick={(e) => a().run(e.currentTarget)}>
              <Icon name="plus" size={13} />
            </button>
          </>
        )}
      </Show>
    </div>
  );
}

/** '최근' 묶음: 모든 워크스페이스의 메인 세션을 최근 활동 순으로. 처음엔 접혀 있다. 줄을 누르면 그 세션 탭을 연다. */
function Recent() {
  const now = useNow();
  const list = createMemo(() => recentSessions(state.listed.filter((p) => online(deviceOf(p))).map((path) => ({ path, entries: toEntries(state.sessions[path] ?? []) }))));
  const [renaming, setRenaming] = createSignal<{ id: string; text: string } | null>(null);
  // 처음 RECENT_FIRST개만 보이고 '더 보기'마다 RECENT_MORE개씩 더 연다. 접었다 펴면 처음 수로 돌아간다('프로젝트' 묶음과 같다).
  const [limit, setLimit] = createSignal(RECENT_FIRST);
  // '폴더 없음' 세션은 이 묶음에만 보이므로 여기서도 이름 바꾸기 · 삭제를 한다.
  const showMenu = (anchor: DOMRect, r: { path: string; entry: SessionEntry }) =>
    sessionMenu(anchor, r.entry, toEntries(state.sessions[r.path] ?? []), r.path, setRenaming);
  return (
    <>
      <GroupHead
        label={t('shell.left.recent')}
        open={state.left.recentOpen}
        probe="shell.left.recent-toggle"
        toggle={() => {
          setLimit(RECENT_FIRST);
          setLeft({ recentOpen: !state.left.recentOpen });
        }}
        class="recent"
        add={{ title: t('shell.left.newSession'), probe: 'shell.left.recent-new', run: () => openNewSession() }}
      />
      <Show when={state.left.recentOpen}>
        <For each={list().slice(0, limit())}>
          {(r) => (
            <div
              class="row"
              classList={{ closed: !r.entry.open }}
              role="button"
              tabindex={0}
              data-nav
              data-probe="shell.left.recent"
              data-session={r.entry.sessionId}
              title={workspaceName(listedEntry(state, r.path)?.title ?? '', r.path)}
              onClick={() => void openSessionTab(r.entry.sessionId, { focus: true })}
              onContextMenu={(ev) => {
                ev.preventDefault();
                void showMenu(new DOMRect(ev.clientX, ev.clientY, 0, 0), r);
              }}
              onKeyDown={(ev) => {
                if (ev.target !== ev.currentTarget) return;
                if (ev.key === 'Enter' || ev.key === ' ') {
                  ev.preventDefault();
                  void openSessionTab(r.entry.sessionId, { focus: true });
                } else if (ev.key === 'ArrowDown' || ev.key === 'ArrowUp') {
                  ev.preventDefault();
                  moveFocus(ev.currentTarget, ev.key === 'ArrowDown' ? 1 : -1);
                } else if (isMenuKey(ev)) {
                  ev.preventDefault();
                  void showMenu(ev.currentTarget.getBoundingClientRect(), r);
                }
              }}
            >
              <StatusDot harness={r.entry.harness} activity={r.entry.open ? r.entry.activity : 'idle'} closed={!r.entry.open} />
              <Show when={renaming()?.id === r.entry.sessionId ? renaming() : null} fallback={<span class="nm">{r.entry.name}</span>}>
                {(edit) => (
                  <RenameInput
                    name={r.entry.name}
                    text={edit().text}
                    onText={(text) => setRenaming({ id: r.entry.sessionId, text })}
                    done={() => setRenaming(null)}
                    save={(name) => renameSession(r.entry.sessionId, name, r.path)}
                  />
                )}
              </Show>
              <span class="r">
                {agoText(r.entry.lastActiveAt, now())}
                <HostMark at={r.path} size={13} />
              </span>
            </div>
          )}
        </For>
        <Show when={list().length > limit()}>
          <button type="button" class="row morer" data-probe="shell.left.more-recent" onClick={() => setLimit(limit() + RECENT_MORE)}>
            {t('shell.left.more')}
          </button>
        </Show>
      </Show>
    </>
  );
}

const rowKey = (r: Row) => (r.type === 'more' ? `more:${r.parent ?? ''}` : `${r.type}:${r.entry.sessionId}`);

/** 그 세션의 탭을 지금 이 창에서 보고 있다. */
function isViewing(sessionId: string): boolean {
  const place = findSessionTab(state, sessionId);
  if (!place || place.window !== null || state.center !== 'tabs' || state.focusPath !== place.path) return false;
  const w = state.workspaces.find((x) => x.path === place.path)!;
  return w.focusGroupId === place.groupId && w.groups[place.groupId].activeTabId === place.tab.id;
}

function WorkspaceSessions(props: { path: string }) {
  const now = useNow();
  const title = () => listedEntry(state, props.path)?.title ?? '';
  const device = () => deviceOf(props.path);
  // 윗단 탭이 닫혀 있다(목록에만 남은 워크스페이스).
  const closed = () => !state.workspaces.some((w) => w.path === props.path);
  // '+': 새 세션 화면으로 가지 않고 하니스를 고르는 메뉴를 띄워, 고르면 이 워크스페이스에 세션 탭을 바로 연다(첫 글 없이).
  const addSession = async (button: HTMLElement) => {
    if (Object.keys(catalog(device()).install).length === 0) await refreshInstall(device());
    const picked = await openMenu(
      button.getBoundingClientRect(),
      HARNESSES.map((h) => ({
        id: h,
        label: isMissing(h, device()) ? `${harnessName(h)} · ${t('newSession.harness.missing')}` : harnessName(h),
        dot: { harness: h, activity: 'idle' as const },
        disabled: isMissing(h, device()),
      })),
      { probe: 'overlay.left-add-session', returnFocus: button },
    );
    if (picked) startSession(props.path, { harness: picked as Harness, prompt: '' });
  };
  // 제목 고치기: 입력 중인 글. 고치지 않으면 null.
  const [headText, setHeadText] = createSignal<string | null>(null);
  const renameProject = async (next: string) => {
    const workspaceId = listedEntry(state, props.path)?.workspaceId;
    if (workspaceId) await request('workspace.rename', { workspaceId, title: next });
  };
  const headMenu = async (anchor: DOMRect) => {
    const picked = await openMenu(
      anchor,
      [
        ...(closed() ? [{ id: 'open', label: t('shell.left.openTab') }, { separator: true as const }] : []),
        { id: 'rename', label: t('shell.session.rename') },
        { separator: true as const },
        { id: 'delete', label: t('shell.left.deleteProject') },
      ],
      { probe: 'overlay.rc-ws-head' },
    );
    if (picked === 'open') openWorkspace(props.path);
    else if (picked === 'rename') setHeadText(title());
    else if (picked === 'delete') await deleteProject(props.path, items().length);
  };
  // 접힘은 프로젝트마다 창 상태에 남는다('프로젝트' 묶음을 닫았다 열어도, 앱을 다시 열어도). 접었다 다시 펴면 처음 모양
  // (메인 6개 + '더 보기', 서브 접힘)으로 돌아간다.
  const open = () => !state.left.folded.includes(props.path);
  const [showAll, setShowAll] = createSignal(false);
  // 서브를 펼친 세션과 '더 보기'로 더 연 수. 접으면 지워져 다시 펼 때 처음 수가 된다.
  const [expanded, setExpanded] = createSignal<ReadonlyMap<string, number>>(new Map());
  // 이름 고치기: 고치는 세션과 입력 중인 글. 목록 응답과 따로 쥔다.
  const [renaming, setRenaming] = createSignal<{ id: string; text: string } | null>(null);
  const items = (): SessionListItem[] => state.sessions[props.path] ?? [];
  const entries = createMemo(() => toEntries(items()));
  const rows = createMemo(() => buildRows(entries(), showAll(), expanded(), isViewing));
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
    const others = state.left.folded.filter((p) => p !== props.path);
    setLeft({ folded: next ? others : [...others, props.path] });
    if (next) {
      setShowAll(false);
      setExpanded(new Map<string, number>());
    }
  };
  const toggleSubs = (id: string) => {
    const next = new Map(expanded());
    if (!next.delete(id)) next.set(id, 0);
    setExpanded(next);
  };
  const showMore = (parent?: string) => {
    if (parent === undefined) setShowAll(true);
    else setExpanded(new Map(expanded()).set(parent, expanded().get(parent)! + SUB_MORE));
  };
  return (
    <>
      <div
        class="wh"
        // 이름은 윗단 탭이 열려 있으면 밝게(shown), 닫혀 있으면 흐리게(closed) 적는다. 접고 편 것과는 관계없다.
        classList={{ shown: !closed(), closed: closed(), offline: !online(device()) }}
        role="button"
        tabindex={0}
        aria-expanded={open()}
        data-nav
        data-probe="shell.left.ws-head"
        // 머리 어디를 눌러도 접고 편다. 워크스페이스를 여는 것은 '+' 왼쪽의 바로가기 단추다.
        onClick={(e) => {
          if (!(e.target as Element).closest('.add, .go')) toggle();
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
          } else if (e.key === 'Enter' || e.key === ' ' || (e.key === 'ArrowRight' && !open()) || (e.key === 'ArrowLeft' && open())) {
            e.preventDefault();
            toggle();
          } else if (e.key === 'ArrowDown' || e.key === 'ArrowUp') {
            e.preventDefault();
            moveFocus(e.currentTarget, e.key === 'ArrowDown' ? 1 : -1);
          }
        }}
      >
        {/* 펼치면 열린 폴더, 접으면 닫힌 폴더 아이콘. */}
        <span class="tw" data-probe="shell.left.ws-toggle">
          <Icon name={open() ? 'folder-open' : 'folder'} size={16} />
        </span>
        <Show when={headText() !== null} fallback={<span class="name">{title()}</span>}>
          <RenameInput name={title()} text={headText()!} onText={setHeadText} done={() => setHeadText(null)} save={renameProject} />
        </Show>
        <span class="sp" />
        <button
          type="button"
          class="go"
          title={t('shell.left.openProject')}
          data-probe="shell.left.ws-open"
          onClick={() => {
            // 바로가기로 열면 접혀 있던 세션 목록도 편다.
            if (!open()) toggle();
            openWorkspace(props.path);
          }}
        >
          <Icon name="open" size={13} />
        </button>
        <button type="button" class="add" title={t('shell.left.addSession')} onClick={(e) => void addSession(e.currentTarget)}>
          <Icon name="plus" size={13} />
        </button>
        <HostMark at={props.path} />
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
                  onMore={showMore}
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
  onMore: (parent?: string) => void;
  onSubs: (id: string) => void;
  workspacePath: string;
  entries: SessionEntry[];
}

function SessionRow(props: RowProps & { row: Row }) {
  const more = () => props.row as Extract<Row, { type: 'more' }>;
  return (
    <Show
      when={props.row.type !== 'more' && (props.row as Exclude<Row, { type: 'more' }>)}
      fallback={
        <button
          type="button"
          class="row morer"
          classList={{ child: !!more().depth, deep: (more().depth ?? 0) > 1 }}
          data-nav
          data-probe={more().parent === undefined ? 'shell.left.more' : 'shell.left.more-subs'}
          onClick={() => props.onMore(more().parent)}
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
  const subCount = () => props.row.subCount;
  const selected = () => isViewing(e().sessionId);
  const ago = () => agoText(e().lastActiveAt, props.now);
  const showMenu = (anchor: DOMRect) => sessionMenu(anchor, e(), props.entries, props.workspacePath, props.setRenaming);
  const editing = () => (props.renaming?.id === e().sessionId ? props.renaming : null);
  return (
    <div
      class="row"
      classList={{ child: props.row.depth > 0, deep: props.row.depth > 1, closed: !e().open, sel: selected(), offline: !online(deviceOf(props.workspacePath)) }}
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
            name={e().name}
            text={edit().text}
            onText={(text) => props.setRenaming({ id: e().sessionId, text })}
            done={() => props.setRenaming(null)}
            save={(name) => renameSession(e().sessionId, name, props.workspacePath)}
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
        <Show when={e().pinnedAt} fallback={ago()}>
          <Icon name="pin" size={13} class="pinned" />
        </Show>
      </span>
    </div>
  );
}

async function setPinned(e: SessionEntry, pinned: boolean, workspacePath: string): Promise<void> {
  try {
    await request('session.setPinned', { sessionId: e.sessionId, pinned });
  } catch (err) {
    void toast({ kind: 'error', message: t('shell.session.pinFailed', [errorText(err)]) });
  }
  void refreshSessions(workspacePath);
}

async function renameSession(sessionId: string, title: string, workspacePath: string): Promise<void> {
  await request('session.rename', { sessionId, title });
  void refreshSessions(workspacePath);
}

/** 줄 안에서 이름을 고치는 칸(세션 줄 · 프로젝트 머리). Enter나 칸을 떠날 때 `save`로 저장하고 Esc는 버린다. */
function RenameInput(props: { name: string; text: string; onText: (t: string) => void; done: () => void; save: (name: string) => Promise<void> }) {
  let input!: HTMLInputElement;
  let finished = false;
  const commit = async () => {
    if (finished) return;
    finished = true;
    const title = input.value.trim();
    const { name, save } = props;
    props.done();
    if (!title || title === name) return;
    try {
      await save(title);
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

/**
 * 프로젝트 삭제(spec/02 6.1절): 확인 창 뒤 이 프로젝트의 Ergane 데이터를 모두 지운다(workspace.delete — 세션마다
 * session.delete와 같은 삭제, 그다음 워크스페이스 폴더). 사용자의 프로젝트 폴더는 그대로다. 확인 창에는 어느 화면에서든 작업
 * 중인 세션을 함께 보이고, 이 화면의 저장하지 못한 수정은 버릴지 따로 묻는다. 다른 화면은 core가 먼저 닫게 한다. 다 지운
 * 뒤에야 탭을 닫고 목록에서 뺀다(실패하면 그대로 두고 사유를 알린다).
 */
async function deleteProject(path: string, sessions: number): Promise<void> {
  const entry = listedEntry(state, path);
  const name = entry?.title ?? path;
  const listed = entry?.workspaceId
    ? await request('session.list', { workspaceId: entry.workspaceId }).catch(() => state.sessions[path] ?? [])
    : [];
  const working = listed
    .filter((i) => i.running && i.activity === 'running')
    .map((i) => ({ label: sessionTitle(i), detail: name, harness: i.model ?? undefined }));
  const choice = await confirm({
    title: t('shell.left.deleteProjectTitle', [name]),
    body: t('shell.left.deleteProjectBody', [sessions]),
    list: working.length > 0 ? [{ header: t('shell.close.sessionsHeader') }, ...working] : undefined,
    actions: [
      { id: 'cancel', label: t('shell.common.cancel') },
      { id: 'delete', label: t('shell.common.delete'), primary: true },
    ],
  });
  if (choice !== 'delete') return;
  const tabs = projectTabs(path);
  const discards = await collectDiscardLines(tabs);
  if (!(await confirmClosing([], discards)) || !(await settleBeforeClose(tabs, discards))) return;
  if (entry?.workspaceId) {
    try {
      await request('workspace.delete', { workspaceId: entry.workspaceId });
    } catch (err) {
      void toast({ kind: 'error', message: t('shell.left.deleteProjectFailed', [errorText(err)]) });
      void refreshSessions(path);
      return;
    }
  }
  forgetWorkspace(path);
}

/** 세션 줄 우클릭 메뉴(spec/02 6.1절): 고정(메인만, 코디네이터를 켰을 때) · 이름 바꾸기 · 세션 삭제(고정된 세션은 누를 수 없다). '프로젝트' 목록과 '최근' 묶음이 같이 쓴다. */
async function sessionMenu(
  anchor: DOMRect,
  entry: SessionEntry,
  all: SessionEntry[],
  workspacePath: string,
  setRenaming: (r: { id: string; text: string }) => void,
): Promise<void> {
  const picked = await openMenu(
    anchor,
    [
      ...(entry.parentSessionId === undefined && coordinatorEnabled(deviceOf(workspacePath)) ? [{ id: 'pin', label: t(entry.pinnedAt ? 'shell.session.unpin' : 'shell.session.pin') }] : []),
      { id: 'rename', label: t('shell.session.rename') },
      { separator: true },
      { id: 'delete', label: t('shell.session.delete'), disabled: !!entry.pinnedAt },
    ],
    { probe: 'overlay.rc-row' },
  );
  if (picked === 'pin') await setPinned(entry, !entry.pinnedAt, workspacePath);
  if (picked === 'rename') setRenaming({ id: entry.sessionId, text: entry.name });
  if (picked === 'delete') await deleteSession(entry, all, workspacePath);
}

/** 세션 삭제: 확인 창(spec/02 2.1절) 뒤 session.delete. 실패하면 세션은 그대로 두고 사유를 알린다. */
async function deleteSession(e: SessionEntry, all: SessionEntry[], workspacePath: string): Promise<void> {
  const subs = subsBelow(all, e.sessionId);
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

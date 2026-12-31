// 앱 상태 store(계획 3.4절). actions.ts의 순수 함수를 같은 이름으로 감싸고, core와 앱 저장소에 닿는 일을 맡는다.
// - 열린 워크스페이스 목록이 바뀌면 setWorkspaces를 부르고 답의 workspaceId를 넣는다(막힘·같은 id는 빼고 알린다).
//   core가 확인한 목록을 따로 쥐고, 요청이 통째로 실패하면 확인되지 않은(새로 연) 폴더를 알림과 함께 되돌린다.
// - state.sessions를 session.list·sessions.changed로 유지한다. 다시 붙으면 새로 받는다.
// - 상태가 바뀌면 window-state.json에 쓴다(복원을 마친 뒤부터).
import { createRoot, createSignal } from 'solid-js';
import { createStore, reconcile, unwrap } from 'solid-js/store';
import type { HostWorkspacesSetResult, SessionListItem } from '@ergane/ui/protocol';
import { readAppSettings, readWindowState, writeWindowState } from '../app_store/api';
import { on, onReady, onWorkspaces, request, setWorkspaces } from '../core/client';
import { online } from '../core/devices';
import { documentGeneration } from '../documentGeneration';
import { setSessionPlace } from '../core/sessionDevice';
import { deviceOf, LOCAL, pathOf, type Device } from '../core/ref';
import { t } from '../i18n';
import { toast } from '../overlays';
import { setFocusSource } from '../ui/windows';
import * as A from './actions';
import { initialState, type AppState, type Center, type ContextDoc, type DiffSource, type NewSessionDraft, type PendingSession, type Tab, type WindowBounds } from './model';

const [state, setState] = createStore<AppState>(initialState());
export { state };

setFocusSource(() => state.focusWindow);

/** 저장을 시작해도 되는가(복원을 마쳤다). */
const [restored, setRestored] = createSignal(false);
export { restored };

/** 고정된 세션의 탭을 연 워크스페이스. 워크스페이스를 열 때마다 한 번 연다(닫으면 뺀다). */
const pinnedShown = new Set<string>();

/** 워크스페이스를 열었으면 고정된 세션의 탭을 연다(spec/02 2.2절). 세션 목록을 아직 받지 않았으면 받은 뒤에 한다. */
function showPinned(s: AppState, path: string): AppState {
  if (pinnedShown.has(path) || !(path in s.sessions) || !A.findWorkspace(s, path)) return s;
  pinnedShown.add(path);
  return A.openPinned(s, path);
}

function apply(fn: (s: AppState) => AppState): void {
  const before = unwrap(state);
  // 어느 길로 바뀌었든 고정된 탭은 칸의 맨 앞에 남는다.
  const next = A.pinnedFirst(fn(before));
  if (next === before) return;
  for (const path of pinnedShown) if (!A.findWorkspace(next, path)) pinnedShown.delete(path);
  // reconcile이 앞 상태를 제자리에서 바꾸므로 복사해 둔다.
  const listed = [...before.listed];
  setState(reconcile(next, { key: 'id', merge: true }));
  // core에는 왼쪽 목록 전체를 등록한다(탭만 닫은 워크스페이스도 세션 목록이 보이게).
  if (state.listed.join('\n') !== listed.join('\n')) {
    if (listedOn(LOCAL).join('\n') !== listed.filter((p) => deviceOf(p) === LOCAL).join('\n')) void syncWorkspaces();
    const changed = new Set([...listed, ...state.listed].filter((p) => !listed.includes(p) || !state.listed.includes(p)).map(deviceOf));
    for (const d of changed) if (d !== LOCAL) void syncRemote(d);
  }
  scheduleSave();
}

const listedOn = (device: Device): string[] => state.listed.filter((p) => deviceOf(p) === device);
/** 그 경로들 가운데 이미 프로젝트로 아는 것의 workspaceId. core는 이 가운데 지운 것을 다시 만들지 않는다. */
const knownIds = (paths: readonly string[]): string[] => paths.flatMap((p) => A.listedEntry(unwrap(state), p)?.workspaceId ?? []);

/** 알린 목록 가운데 지운 프로젝트라고 답한 것을 받는 곳(shell/release.ts). */
let onDeleted: (paths: string[]) => void = () => undefined;
export function setDeletedHandler(fn: (paths: string[]) => void): void {
  onDeleted = fn;
}
// 목록을 받기 전에 되살린 탭의 세션은 그 탭이 든 워크스페이스의 기기 것이다.
setSessionPlace((id) => {
  const at = A.findSessionTab(unwrap(state), id);
  return at ? deviceOf(at.path) : undefined;
});

// ─── 감싼 동작 ───

export const openWorkspace = (path: string, opts?: { stay?: boolean }) => apply((s) => showPinned(A.openWorkspace(s, path, opts), path));
export const closeWorkspace = (path: string) => apply((s) => A.closeWorkspace(s, path));
export const forgetWorkspace = (path: string) => apply((s) => A.forgetWorkspace(s, path));
export const focusWorkspace = (path: string) => apply((s) => A.focusWorkspace(s, path));
export const stepWorkspace = (dir: 1 | -1) => apply((s) => A.stepWorkspace(s, dir));
export const setSideBySide = (group: string[]) => apply((s) => A.setSideBySide(s, group));
export const removeFromSplit = (path: string) => apply((s) => A.removeFromSplit(s, path));
export const dropWorkspace = (path: string, target: string, side: 'left' | 'right') => apply((s) => A.dropWorkspace(s, path, target, side));
export const moveWorkspace = (path: string, to: number) => apply((s) => A.moveWorkspace(s, path, to));
export const setSplitSize = (count: number, i: number, boundary: number) => apply((s) => A.setSplitSize(s, count, i, boundary));
export const openSplit = (path: string) => apply((s) => A.openSplit(s, path));
export const closeSplit = () => apply((s) => A.closeSplit(s));
export const openTab = (path: string, tab: Tab, opts?: A.OpenTabOptions) =>
  apply((s) => A.openTab(s, path, tab, opts));
/** 확인 없이 뺀다. 사용자가 닫는 길은 shell/closing의 requestCloseTabs다(beforeClose·모은 확인). */
export const closeTab = (tabId: string, next?: string) => apply((s) => A.closeTab(s, tabId, next));
export const closeTabs = (tabIds: readonly string[]) => apply((s) => A.closeTabs(s, tabIds));
export const focusTab = (tabId: string) => apply((s) => A.focusTab(s, tabId));
export const setTabData = (tabId: string, data: unknown) => apply((s) => A.setTabData(s, tabId, data));
export const moveTab = (tabId: string, groupId: string, index: number) => apply((s) => A.moveTab(s, tabId, groupId, index));
export const splitGroup = (groupId: string, dir: 'row' | 'column', tabId?: string) =>
  apply((s) => A.splitGroup(s, groupId, dir, tabId));
export const focusGroup = (groupId: string) => apply((s) => A.focusGroup(s, groupId));
export const setGroupLocked = (groupId: string, locked: boolean) => apply((s) => A.setGroupLocked(s, groupId, locked));
export const dropTab = (tabId: string, groupId: string, zone: A.Zone) =>
  apply((s) => A.dropTab(s, tabId, groupId, zone));
export const resizeLayout = (view: A.ViewRef, at: number[], sizes: number[]) => apply((s) => A.resizeLayout(s, view, at, sizes));
export const moveTabToWindow = (tabId: string) => apply((s) => A.moveTabToWindow(s, tabId));
export const moveTabToMain = (tabId: string) => apply((s) => A.moveTabToMain(s, tabId));
/** 새 창을 닫는다. 남은 탭은 메인 창으로 돌아간다. */
export const closeWindow = (id: string) => apply((s) => A.closeWindow(s, id));
export const setFocusWindow = (id: string | null) => apply((s) => A.setFocusWindow(s, id));
export const setWindowBounds = (id: string, bounds: WindowBounds) => apply((s) => A.setWindowBounds(s, id, bounds));
export const setCenter = (center: Center) => apply((s) => A.setCenter(s, center));
/** 전체 화면을 닫고 직전 화면으로 돌아간다(A.closeScreen). 메모리·설정 화면도 이것을 쓴다. */
export const closeScreen = () => apply((s) => A.closeScreen(s));
/**
 * 사용자가 정한 패널 폭(VS Code처럼). `state.left.width`·`state.rightPanel.width`는 창이 좁아 줄어든 '보이는 폭'이고, 창이 다시
 * 넓어지면 이 폭으로 돌아간다. 저장하는 것도 이 폭이다(좁은 창에서 끝내도 다음 실행에 정한 폭이 남는다).
 */
const wanted = { left: initialState().left.width, right: initialState().rightPanel.width };
const withWanted = (s: AppState): AppState => ({
  ...s,
  left: { ...s.left, width: wanted.left },
  rightPanel: { ...s.rightPanel, width: wanted.right },
});
/** 패널 폭을 정한 폭에서 창 폭에 맞춘다(가운데 최소 400, A.fitPanels). */
const fit = (s: AppState, dragging?: 'left' | 'right') => A.fitPanels(withWanted(s), window.innerWidth, dragging);
export const setRightPanel = (patch: Partial<AppState['rightPanel']>) =>
  apply((s) => {
    const n = A.setRightPanel(s, patch);
    if (patch.width !== undefined) wanted.right = n.rightPanel.width;
    return fit(n);
  });
export const setLeft = (patch: Partial<AppState['left']>) =>
  apply((s) => {
    const n = A.setLeft(s, patch);
    if (patch.width !== undefined) wanted.left = n.left.width;
    return fit(n);
  });
/** 가장자리 끌기. 넘치면 끄는 쪽을 줄인다. 끈 폭이 정한 폭이다. */
export const resizeLeft = (width: number) =>
  apply((s) => {
    const n = A.setLeft(s, { width });
    wanted.left = n.left.width;
    return fit(n, 'left');
  });
export const resizeRight = (width: number) =>
  apply((s) => {
    const n = A.setRightPanel(s, { width });
    wanted.right = n.rightPanel.width;
    return fit(n, 'right');
  });
/** 세션(셸이면 터미널) 탭을 열고 그 탭의 id를 돌려준다. */
export function startSession(workspacePath: string, pending: PendingSession, groupId?: string): string {
  const tabId = A.newId('t');
  apply((s) => A.startSession(s, workspacePath, pending, tabId, groupId));
  return tabId;
}
export const openFileTab = (path: string, opts?: { line?: number; beside?: boolean; groupId?: string }) =>
  apply((s) => A.openFileTab(s, path, opts));
export const openFileTabIn = (path: string, groupId: string, zone: A.Zone) =>
  apply((s) => A.openFileTabIn(s, path, groupId, zone));
export const renameFileTabs = (from: string, to: string) => apply((s) => A.renameFileTabs(s, from, to));
export const setSourceView = (path: string, on: boolean) => apply((s) => A.setSourceView(s, path, on));
export const openDiffTab = (src: DiffSource, opts?: { beside?: boolean }) => apply((s) => A.openDiffTab(s, src, opts));
export const openContext = (path: string, doc?: ContextDoc) => apply((s) => A.openContext(s, path, doc));
export const openNewSession = (d?: NewSessionDraft) => apply((s) => A.openNewSession(s, d));
export const clearNewSessionDraft = () => apply((s) => A.clearNewSessionDraft(s));
export const setNewSessionFolder = (path: string | null) => apply((s) => A.setNewSessionFolder(s, path));
export const serialize = () => A.serialize(withWanted(unwrap(state)));
export const findSessionTab = (sessionId: string) => A.findSessionTab(unwrap(state), sessionId);

/** 그 세션의 워크스페이스. state.sessions에 없으면 열린 워크스페이스의 session.list를 다시 받아 찾고, 그래도 없으면 null. */
export async function workspaceOfSession(sessionId: string): Promise<string | null> {
  const known = A.workspaceOfSession(unwrap(state), sessionId);
  if (known !== null) return known;
  await refreshAllSessions();
  const found = A.workspaceOfSession(unwrap(state), sessionId);
  if (found !== null) return found;
  // 이 앱이 모르는 워크스페이스의 세션(다른 기기가 새 폴더를 열어 띄운 것)이면 core의 목록에서 찾는다.
  await adoptKnownWorkspaces(LOCAL);
  return A.workspaceOfSession(unwrap(state), sessionId);
}

/** 사용자가 골라 새 탭으로 연 세션. 원격에서 끝난 세션이라도 이어 띄운다(되살린 탭과 가른다). 탭 몸체가 뜰 때 꺼내 간다. */
export const openedByUser = new Set<string>();

/** 세션 탭을 연다(이미 열렸으면 focus일 때만 초점을 옮긴다). 그 세션의 워크스페이스를 모르면 목록을 다시 받아 찾고, 없으면 무시한다. */
export async function openSessionTab(sessionId: string, opts: { focus: boolean; beside?: boolean }): Promise<void> {
  if (A.findSessionTab(unwrap(state), sessionId) === null && (await workspaceOfSession(sessionId)) === null) return;
  if (opts.focus && A.findSessionTab(unwrap(state), sessionId) === null) openedByUser.add(sessionId);
  apply((s) => A.openSessionTab(s, sessionId, opts));
}

// ─── 워크스페이스 목록 ↔ core ───

/** core가 마지막으로 확인한 워크스페이스 경로(답이 id를 준 경로). 복원한 워크스페이스는 지난 실행에서 확인된 것으로 본다. */
let confirmed: string[] = [];
/** 보낸 차례와, 답(또는 실패)을 반영한 마지막 차례. 늦게 온 앞 차례의 답은 버린다. */
let syncSeq = 0;
let settledSeq = 0;
/** 반영하지 않은 차례마다 보낸 목록(경로를 정렬해 이은 글). 채널로 온 답의 차례를 찾는 데 쓴다. */
const sentLists = new Map<number, string>();
/** 마지막 전송이 core에 닿지 못했다. 다시 붙으면 지금 목록을 다시 보낸다(다음 전송은 어차피 지금 목록을 보낸다). */
let unsent = false;

const listKey = (paths: string[]) => [...paths].sort().join('\n');

/** 차례 seq의 결과를 반영한다. 이미 더 늦은 차례를 반영했으면 버린다. */
function settle(seq: number, outcome: { result: HostWorkspacesSetResult } | { error: unknown }): void {
  if (seq < settledSeq) return;
  settledSeq = seq;
  for (const k of sentLists.keys()) if (k < seq) sentLists.delete(k);
  if ('result' in outcome) {
    if (seq === syncSeq) unsent = false;
    applyIds(outcome.result);
  } else if (seq === syncSeq) {
    // 뒤에 보낸 목록이 있으면 그 답이 정한다.
    rollBack(errorText(outcome.error));
  }
}

/** 지금 목록을 core에 알린다. 백엔드가 하나씩 보내고 마지막 목록만 남기므로 여기서는 부르기만 한다. */
function syncWorkspaces(): Promise<void> {
  const paths = listedOn(LOCAL);
  const seq = ++syncSeq;
  sentLists.set(seq, listKey(paths));
  return setWorkspaces(paths, LOCAL, knownIds(paths)).then(
    (result) => settle(seq, { result }),
    (error: unknown) => settle(seq, { error }),
  );
}

/**
 * 원격 기기에 그 기기의 목록을 알린다. 끊겨 있으면 보내지 않는다(붙을 때 다시 보낸다). 실패해도 목록에서 빼지 않는다 — 네트워크 탓일 수 있고,
 * 정말 열 수 없는 폴더는 답이 따로 알려 준다.
 */
function syncRemote(device: Device): Promise<void> {
  if (!online(device)) return Promise.resolve();
  const paths = listedOn(device);
  return setWorkspaces(paths, device, knownIds(paths)).then(
    (result) => applyRemoteIds(device, result),
    () => undefined,
  );
}

/** 채널(onWorkspaces)로 온 답: 같은 목록을 보낸 가장 늦은 차례의 답으로 친다. 그런 차례가 없으면(이미 지난 목록) 버린다. */
function onChannelAnswer(result: HostWorkspacesSetResult): void {
  const key = listKey(result.workspaces.map((r) => r.path));
  let seq = 0;
  for (const [k, v] of sentLists) if (v === key && k > seq) seq = k;
  if (seq > 0) settle(seq, { result });
}

/**
 * 목록 요청이 통째로 실패했다. 확인된 목록과 id는 그대로 두고, 확인되지 않은 폴더는 닫는다(그러면 확인된 목록을 다시 보낸다).
 * 닫은 폴더가 아직 확인 목록에 남아 있으면(core는 아직 연 것으로 안다) 다시 붙을 때 다시 보낸다.
 */
function rollBack(reason: string): void {
  unsent = true;
  const extra = listedOn(LOCAL).filter((p) => !confirmed.includes(p));
  if (extra.length === 0) {
    toast({ kind: 'error', message: t('shell.workspace.syncFailed', [reason]) });
    return;
  }
  toast({ kind: 'error', message: t('shell.workspace.openFailed', [extra.join(', '), reason]) });
  apply((s) => extra.reduce(A.forgetWorkspace, s));
}

function applyIds(result: HostWorkspacesSetResult): void {
  const gone = takeIds(LOCAL, result);
  confirmed = result.workspaces.filter((r) => (r.workspaceId !== null || r.deleted) && !gone.has(r.path)).map((r) => r.path);
}

const applyRemoteIds = (device: Device, result: HostWorkspacesSetResult): void => void takeIds(device, result);

/** 답의 id를 넣고, 막혔거나 겹친 폴더를 빼고 알린다. 뺀 경로를 돌려준다. */
function takeIds(device: Device, result: HostWorkspacesSetResult): Set<string> {
  const before = unwrap(state);
  const { state: next, dropped, deleted } = A.applyWorkspaceIds(before, result);
  // id가 새로 생겼거나 바뀐 워크스페이스, 그리고 목록을 아직 받지 않은 워크스페이스(복원한 것)는 세션 목록을 받는다.
  const newIds = next.listed.filter(
    (p) => deviceOf(p) === device && !deleted.includes(p) && (A.listedEntry(next, p)?.workspaceId !== A.listedEntry(before, p)?.workspaceId || !(p in before.sessions)),
  );
  apply(() => next);
  for (const d of dropped) {
    const message =
      d.reason === 'blocked'
        ? t('shell.workspace.blocked', [pathOf(d.path), d.message ?? ''])
        : t('shell.workspace.duplicate', [pathOf(d.path), pathOf(d.other ?? '')]);
    toast({ kind: 'error', message });
  }
  for (const p of newIds) void refreshSessions(p);
  if (deleted.length > 0) onDeleted(deleted);
  return new Set(dropped.map((d) => d.path));
}

// ─── 세션 목록 ───

/** '창 복원'을 끄고 켠 앱에서, 지난번에 열려 있던 워크스페이스. 고정된 세션이 있으면 목록을 받은 뒤 연다(spec/02 2.2절). */
const lastOpen = new Set<string>();

function reopenPinned(s: AppState, path: string): AppState {
  const back = lastOpen.delete(path) && s.sessions[path]?.some((i) => i.pinnedAt);
  return showPinned(back ? A.openWorkspace(s, path, { stay: true }) : s, path);
}

export async function refreshSessions(path: string): Promise<void> {
  const workspaceId = A.listedEntry(unwrap(state), path)?.workspaceId;
  if (!workspaceId) return;
  try {
    const items: SessionListItem[] = await request('session.list', { workspaceId });
    apply((s) => reopenPinned(A.setSessions(s, path, items), path));
  } catch {
    // 연결이 끊겼으면 다시 붙을 때 새로 받는다.
  }
}

/** Ergane 저장소의 워크스페이스 전부(workspace.list)를 왼쪽 목록에 더하고 그 세션 목록을 받는다. */
export async function adoptKnownWorkspaces(device: Device): Promise<void> {
  try {
    const r = await request('workspace.list', {}, device);
    const before = new Set(state.listed);
    apply((s) => A.adoptWorkspaces(s, r.workspaces.map((w) => ({ path: w.workspacePath, title: w.title, workspaceId: w.workspaceId }))));
    await Promise.all(state.listed.filter((p) => !before.has(p)).map((p) => refreshSessions(p)));
  } catch {
    // 연결이 끊겼으면 다시 붙을 때 새로 받는다.
  }
}

export async function refreshAllSessions(device?: Device): Promise<void> {
  const paths = device === undefined ? state.listed : listedOn(device);
  await Promise.all(paths.map((p) => refreshSessions(p)));
}

export function errorText(e: unknown): string {
  return e instanceof Error ? e.message : String(e);
}

// ─── 저장 ───

let saveTimer: ReturnType<typeof setTimeout> | undefined;
let saving: Promise<void> = Promise.resolve();

function scheduleSave(): void {
  if (!restored()) return;
  clearTimeout(saveTimer);
  saveTimer = setTimeout(() => void saveNow(), 400);
}

/** 쓰기를 줄 세운다. 앞 쓰기가 끝난 뒤 그때의 상태를 쓰므로 마지막에 쓰이는 것이 최신이다. */
function saveNow(): Promise<void> {
  saveTimer = undefined;
  saving = saving.then(() => writeWindowState(A.serialize(withWanted(unwrap(state)))).catch(() => undefined));
  return saving;
}

/** 미뤄 둔 창 상태 저장을 바로 하고 쓰기를 마칠 때까지 기다린다(종료를 승인한 뒤). */
export function flushSave(): Promise<void> {
  if (saveTimer === undefined) return saving;
  clearTimeout(saveTimer);
  return saveNow();
}

/** 이 앱이 띄운 첫 문서가 아니다(창을 다시 불러왔다). */
const reloaded = () => documentGeneration().then((g) => g > 1, () => false);

/** 문서가 뜰 때 한 번: 앱 설정 '창 복원'이 켜져 있거나 창을 다시 불러왔으면 지난 워크스페이스와 탭을 되살린다. 탭 화면에서 끝냈으면 그 화면, 아니면 새 세션 화면으로 연다. */
export async function restoreWindow(): Promise<void> {
  try {
    const settings = await readAppSettings();
    const saved = await readWindowState();
    const bring = settings.restoreWindow || (await reloaded());
    if (saved && !bring) for (const w of A.restore(saved).workspaces) lastOpen.add(w.path);
    if (bring) {
      if (saved) {
        const back = A.restore(saved);
        wanted.left = back.left.width;
        wanted.right = back.rightPanel.width;
        setState(reconcile(fit(back), { key: 'id', merge: true }));
      }
    }
    confirmed = listedOn(LOCAL);
  } catch {
    // 저장소를 못 읽으면 빈 상태로 시작한다.
  }
  setRestored(true);
  void syncWorkspaces();
}

/** 창 폭이 바뀌면 패널 폭을 정한 폭에서 다시 맞춘다(좁아지면 줄고, 다시 넓어지면 돌아온다). */
function fitToWindow(): void {
  apply((s) => {
    const n = fit(s);
    return n.left.width === s.left.width && n.rightPanel.width === s.rightPanel.width ? s : n;
  });
}

const ADOPT_QUIET = 300;
const adoptTimers = new Map<Device, ReturnType<typeof setTimeout>>();

/** core 이벤트 구독. 공통 틀이 한 번 부른다. */
export function connectStore(): () => void {
  return createRoot((dispose) => {
    window.addEventListener('resize', fitToWindow);
    const offs = [
      on('sessions.changed', (p, _epoch, device = LOCAL) => {
        const path = state.listed.find((x) => A.listedEntry(unwrap(state), x)?.workspaceId === p.workspaceId);
        if (path) void refreshSessions(path);
        // 워크스페이스 제목을 고쳐도 이 알림이 온다(어느 화면에서 고쳤든). 몰려 오는 알림은 한 번으로 묶어 목록을 다시 받는다.
        clearTimeout(adoptTimers.get(device));
        adoptTimers.set(device, setTimeout(() => void adoptKnownWorkspaces(device), ADOPT_QUIET));
      }),
      // 다시 붙으면 목록을 새로 받는다(백엔드가 마지막 워크스페이스 목록을 다시 보내고 그 답이 onWorkspaces로 온다).
      onWorkspaces((r, _epoch, device = LOCAL) => (device === LOCAL ? onChannelAnswer(r) : applyRemoteIds(device, r))),
      onReady(({ reconnected, device = LOCAL }) => {
        void adoptKnownWorkspaces(device);
        if (device !== LOCAL) {
          void syncRemote(device);
          void refreshAllSessions(device);
          return;
        }
        if (!reconnected) return;
        if (unsent) void syncWorkspaces();
        void refreshAllSessions(LOCAL);
      }),
    ];
    return () => {
      window.removeEventListener('resize', fitToWindow);
      for (const timer of adoptTimers.values()) clearTimeout(timer);
      offs.forEach((off) => off());
      dispose();
    };
  });
}

/** 호스트를 목록에서 뺐다: 그 기기의 워크스페이스와 탭을 이 앱에서 없앤다. 원격의 프로젝트와 세션은 그대로다. */
export function forgetDevice(device: Device): void {
  apply((s) => s.listed.filter((p) => deviceOf(p) === device).reduce(A.forgetWorkspace, s));
}

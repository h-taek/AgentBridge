import { readRef } from '../core/ref';
// 공통 틀의 사용자 동작: 탭·워크스페이스 닫기 확인(spec/02 2.2절), 폴더 열기, 경로 복사, Finder에 표시.
import { open as openDialog } from '@tauri-apps/plugin-dialog';
import { readAppSettings } from '../app_store/api';
import { call } from '../invoke';
import { t } from '../i18n';
import { confirm, openMenu, toast, type ConfirmLine } from '../overlays';
import { pickRemoteFolder } from '../overlays/remote';
import { allTabs, allViews, findTab, isPinnedTab, sessionIdOf, sessionTitle, tabsOf } from '../state/actions';
import type { Tab } from '../state/model';
import { closeTabs, closeWorkspace, errorText, flushSave, openWorkspace, state } from '../state/store';
import { getTabKind } from '../tabs/registry';
import { askRemoteEnd, endRemote } from '../tabs/session/remoteClose';

/** 탭들의 quitItem을 모은다(창 닫기·탭 여럿 닫기 확인의 줄). */
export async function collectQuitLines(tabs: readonly Tab[]): Promise<ConfirmLine[]> {
  const lines = await Promise.all(
    tabs.map(async (tab) => {
      const kind = getTabKind(tab.kind);
      try {
        return (await kind?.quitItem?.(tab as never)) ?? null;
      } catch {
        return null;
      }
    }),
  );
  return lines.flatMap((l) => (l ? [{ label: l.label, detail: l.workspace, harness: l.harness }] : []));
}

/** 탭들의 discardItem을 모은다(닫으면 사라질 저장 못 한 수정). 앱 설정과 상관없이 모은다. */
export async function collectDiscardLines(tabs: readonly Tab[]): Promise<ConfirmLine[]> {
  const lines = await Promise.all(
    tabs.map(async (tab) => {
      try {
        return (await getTabKind(tab.kind)?.discardItem?.(tab as never)) ?? null;
      } catch {
        return null;
      }
    }),
  );
  return lines.flatMap((l) => (l ? [{ label: l.label, detail: l.workspace }] : []));
}

/** 고정된 세션 탭의 줄(워크스페이스를 닫으면 함께 끝난다). */
function pinnedLines(tabs: readonly Tab[]): ConfirmLine[] {
  return tabs
    .filter((tab) => isPinnedTab(state, tab))
    .flatMap((tab) => {
      const path = findTab(state, tab.id)?.path ?? '';
      const item = state.sessions[path]?.find((i) => i.sessionId === sessionIdOf(tab));
      const detail = state.workspaces.find((w) => w.path === path)?.title ?? path;
      return item ? [{ label: sessionTitle(item), detail, harness: item.model ?? undefined }] : [];
    });
}

/**
 * 모은 줄이 있으면 한 번 묻는다. 닫아도 되면 true. 작업 중인 세션과 저장 못 한 수정이 둘 다 있으면 한 창에 두 묶음으로
 * 모은다(spec/02 2.2절의 '한 창에 모은다'). `pinnedOnly`면 `sessions`가 작업 중이 아닌 고정된 세션뿐이다.
 */
export async function confirmClosing(sessions: ConfirmLine[], discards: ConfirmLine[] = [], pinnedOnly = false): Promise<boolean> {
  if (sessions.length === 0 && discards.length === 0) return true;
  const both = sessions.length > 0 && discards.length > 0;
  const choice = await confirm({
    probe: 'overlay.quit',
    title: t(
      both && !pinnedOnly
        ? 'shell.close.bothTitle'
        : discards.length
          ? 'shell.close.discardTitle'
          : pinnedOnly
            ? 'shell.close.pinnedTitle'
            : 'shell.close.title',
    ),
    body: discards.length ? t('shell.close.discardBody') : undefined,
    list: both
      ? [{ header: t(pinnedOnly ? 'shell.close.pinnedHeader' : 'shell.close.sessionsHeader') }, ...sessions, { header: t('shell.close.discardsHeader') }, ...discards]
      : [...sessions, ...discards],
    actions: [
      { id: 'cancel', label: t('shell.common.cancel') },
      { id: 'close', label: t('shell.common.close'), primary: true },
    ],
  });
  return choice === 'close';
}

/** 같은 줄을 두 번 묻지 않으려고 줄을 글자로 바꾼다. */
const lineKey = (l: ConfirmLine) => (typeof l === 'string' ? l : 'header' in l ? `#${l.header}` : `${l.label}\u0000${l.detail ?? ''}`);

/** 다시 모으기 횟수 상한. */
const RECHECK_LIMIT = 5;

const changedSinceDiscard = (tabs: readonly Tab[]) =>
  tabs.some((tab) => getTabKind(tab.kind)?.changedSinceDiscard?.(tab as never));

/**
 * 닫기 확정 직전: 앞서 모은 뒤 새 수정이 생긴 탭이 있으면 discardItem을 다시 모아 저장을 마치고, 새로 생긴 줄만 묻는다.
 * 닫아도 되면 true. 마지막 확인이 동기라 호출한 쪽이 곧바로 닫으면 그 사이 입력이 끼지 않는다.
 * 상한만큼 다시 모아도 새 수정이 이어지면, 탭·워크스페이스 닫기('refuse')는 닫지 않고 알린다. 앱 종료('proceed')는 그대로
 * 가고 편집기가 종료 처리기(beforeQuit)에서 입력을 잠그고 그때 내용으로 마지막 저장을 한다.
 */
export async function settleBeforeClose(
  tabs: readonly Tab[],
  asked: readonly ConfirmLine[],
  stillChanging: 'refuse' | 'proceed' = 'refuse',
): Promise<boolean> {
  const seen = new Set(asked.map(lineKey));
  for (let i = 0; i < RECHECK_LIMIT; i++) {
    if (!changedSinceDiscard(tabs)) return true;
    const fresh = (await collectDiscardLines(tabs)).filter((l) => !seen.has(lineKey(l)));
    if (fresh.length > 0 && !(await confirmClosing([], fresh))) return false;
    for (const l of fresh) seen.add(lineKey(l));
  }
  if (stillChanging === 'proceed' || !changedSinceDiscard(tabs)) return true;
  void toast({ kind: 'warn', message: t('shell.close.stillEditing') });
  return false;
}

/** 그 프로젝트의 탭 전부(새 창의 것까지). */
export const projectTabs = (path: string): Tab[] =>
  allViews(state)
    .filter((v) => v.path === path)
    .flatMap(tabsOf);

/** 묻지 않고 저장을 마친다. 저장하지 못한 수정의 이름을 돌려준다(없으면 빈 목록). */
export async function saveWithoutAsking(tabs: readonly Tab[]): Promise<string[]> {
  for (let i = 0; ; i++) {
    const lines = await collectDiscardLines(tabs);
    const failed = lines.map((l) => (typeof l === 'string' ? l : 'label' in l ? l.label : ''));
    if (failed.length > 0 || !changedSinceDiscard(tabs)) return failed;
    // 저장하는 동안 계속 친다.
    if (i === RECHECK_LIMIT) {
      return tabs.filter((tab) => changedSinceDiscard([tab])).map((tab) => getTabKind(tab.kind)?.title(tab as never) ?? tab.title);
    }
  }
}

/** 앱 설정 '닫기 전 확인'은 닫을 때마다 읽는다(spec/02 2.2절). 못 읽으면 켠 것으로 본다. */
async function confirmEnabled(): Promise<boolean> {
  try {
    return (await readAppSettings()).confirmClose;
  } catch {
    return true;
  }
}

/**
 * 사용자가 탭을 닫는다. 하나면 그 종류의 beforeClose(세션 탭의 닫기 확인), 여럿이면 quitItem을 모아 확인 창 하나.
 * 저장 못 한 수정(discardItem)은 앱 설정과 상관없이 늘 같은 확인 창에 모아 묻는다.
 * 취소하면 아무 탭도 닫지 않는다. 닫았으면 true. 고정된 세션의 탭은 빼고 닫는다(spec/02 2.2절).
 */
export async function requestCloseTabs(tabIds: readonly string[]): Promise<boolean> {
  const tabs = tabIds.flatMap((id) => {
    const place = findTab(state, id);
    return place && !isPinnedTab(state, place.tab) ? [place.tab] : [];
  });
  if (tabs.length === 0) return false;
  const discards = await collectDiscardLines(tabs);
  const enabled = await confirmEnabled();
  if (tabs.length === 1 && discards.length === 0) {
    const kind = getTabKind(tabs[0].kind);
    if (enabled && kind?.beforeClose && !(await kind.beforeClose(tabs[0] as never))) return false;
  } else if (!(await confirmClosing(enabled && tabs.length > 1 ? await collectQuitLines(tabs) : [], discards))) {
    return false;
  }
  const ending = await askRemoteEnd(tabs, enabled);
  if (!ending || !(await settleBeforeClose(tabs, discards))) return false;
  closeTabs(tabs.map((x) => x.id));
  endRemote(ending);
  return true;
}

/** 프로젝트와 함께 닫힐 새 창의 탭을 보이고 묻는다. */
async function confirmWindows(tabs: readonly Tab[]): Promise<boolean> {
  const choice = await confirm({
    probe: 'overlay.close-windows',
    title: t('shell.close.windowsTitle'),
    list: tabs.map((tab) => ({ label: getTabKind(tab.kind)?.title(tab as never) || tab.title })),
    actions: [
      { id: 'cancel', label: t('shell.common.cancel') },
      { id: 'close', label: t('shell.common.close'), primary: true },
    ],
  });
  return choice === 'close';
}

/** 워크스페이스 탭을 닫는다(그 안의 탭과 새 창을 모두 닫는 것과 같아 quitItem을 모아 묻는다). */
export async function requestCloseWorkspaces(paths: readonly string[]): Promise<boolean> {
  const targets = state.workspaces.filter((w) => paths.includes(w.path));
  if (targets.length === 0) return false;
  const closing = new Set(targets.map((w) => w.path));
  const tabs = allViews(state)
    .filter((v) => closing.has(v.path))
    .flatMap(tabsOf);
  const enabled = await confirmEnabled();
  const working = enabled ? await collectQuitLines(tabs) : [];
  const seen = new Set(working.map(lineKey));
  const pinned = enabled ? pinnedLines(tabs).filter((l) => !seen.has(lineKey(l))) : [];
  const discards = await collectDiscardLines(tabs);
  const lines = [...working, ...pinned];
  // 함께 닫힐 새 창은 메인 창에서 보이지 않을 수 있다. 다른 물을 것이 없고 설정이 꺼져 있어도 알린다.
  const windows = state.windows.filter((w) => closing.has(w.path)).flatMap(tabsOf);
  if (lines.length === 0 && discards.length === 0 && windows.length > 0 && !(await confirmWindows(windows))) return false;
  if (!(await confirmClosing(lines, discards, working.length === 0 && pinned.length > 0))) return false;
  const ending = await askRemoteEnd(tabs, enabled);
  if (!ending) return false;
  // 뿌리가 풀리기(closeWorkspace) 전에 그 뒤 수정까지 저장을 마친다.
  if (!(await settleBeforeClose(tabs, discards))) return false;
  for (const w of targets) closeWorkspace(w.path);
  endRemote(ending);
  return true;
}

/** 시스템 폴더 고르기 창으로 워크스페이스를 연다. */
export async function pickWorkspaceFolder(): Promise<void> {
  try {
    const picked = await openDialog({ directory: true, multiple: false });
    if (typeof picked === 'string') openWorkspace(readRef(picked));
  } catch (e) {
    void toast({ kind: 'error', message: t('shell.action.failed', [errorText(e)]) });
  }
}

/** SSH 호스트를 붙이고 그 기기의 폴더를 연다. */
export async function pickRemoteWorkspace(): Promise<void> {
  const picked = await pickRemoteFolder();
  if (picked) openWorkspace(readRef(picked));
}

/** 프로젝트를 여는 메뉴: 이 기기의 폴더 · SSH 호스트. */
export async function openWorkspaceMenu(button: HTMLElement): Promise<void> {
  const picked = await openMenu(
    button.getBoundingClientRect(),
    [
      { id: 'folder', label: t('shell.left.openFolder') },
      { id: 'host', label: t('remote.openHost') },
    ],
    { probe: 'overlay.project-add', returnFocus: button },
  );
  if (picked === 'folder') await pickWorkspaceFolder();
  else if (picked === 'host') await pickRemoteWorkspace();
}

export async function copyText(text: string): Promise<void> {
  try {
    await navigator.clipboard.writeText(text);
  } catch (e) {
    void toast({ kind: 'error', message: t('shell.action.failed', [errorText(e)]) });
  }
}

/** Finder에 표시. 백엔드 fs 모듈(D4)의 fs_reveal을 부른다. */
export async function revealInFinder(path: string): Promise<void> {
  try {
    await call('fs_reveal', { path });
  } catch (e) {
    void toast({ kind: 'error', message: t('shell.action.failed', [errorText(e)]) });
  }
}

/**
 * 창 다시 불러오기(VS Code Reload Window). 세션은 core에서 그대로 돌고 다시 붙는다. 편집기의 저장 못 한 수정은 닫기와 같이
 * 모아 저장을 마치고, 저장하지 못한 것이 있으면 묻는다. 창 상태를 저장한 뒤 문서를 다시 읽는다.
 */
export async function reloadWindow(reload: () => void = () => location.reload()): Promise<void> {
  const tabs = allTabs(state);
  const discards = await collectDiscardLines(tabs);
  if (!(await confirmClosing([], discards))) return;
  if (!(await settleBeforeClose(tabs, discards))) return;
  await flushSave();
  reload();
}

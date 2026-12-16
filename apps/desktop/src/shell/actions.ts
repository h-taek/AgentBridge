// 공통 틀의 사용자 동작: 탭·워크스페이스 닫기 확인(spec/02 2.2절), 폴더 열기, 경로 복사, Finder에 표시.
import { open as openDialog } from '@tauri-apps/plugin-dialog';
import { readAppSettings } from '../app_store/api';
import { call } from '../invoke';
import { t } from '../i18n';
import { confirm, toast, type ConfirmLine } from '../overlays';
import { findTab } from '../state/actions';
import type { Tab } from '../state/model';
import { closeTabs, closeWorkspace, errorText, openWorkspace, state } from '../state/store';
import { getTabKind } from '../tabs/registry';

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

/**
 * 모은 줄이 있으면 한 번 묻는다. 닫아도 되면 true. 작업 중인 세션과 저장 못 한 수정이 둘 다 있으면 한 창에 두 묶음으로
 * 모은다(spec/02 2.2절의 '한 창에 모은다').
 */
export async function confirmClosing(sessions: ConfirmLine[], discards: ConfirmLine[] = []): Promise<boolean> {
  if (sessions.length === 0 && discards.length === 0) return true;
  const both = sessions.length > 0 && discards.length > 0;
  const choice = await confirm({
    title: t(both ? 'shell.close.bothTitle' : discards.length ? 'shell.close.discardTitle' : 'shell.close.title'),
    body: discards.length ? t('shell.close.discardBody') : undefined,
    list: both
      ? [{ header: t('shell.close.sessionsHeader') }, ...sessions, { header: t('shell.close.discardsHeader') }, ...discards]
      : [...sessions, ...discards],
    actions: [
      { id: 'cancel', label: t('shell.common.cancel') },
      { id: 'close', label: t('shell.common.close'), primary: true },
    ],
  });
  return choice === 'close';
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
 * 취소하면 아무 탭도 닫지 않는다. 닫았으면 true.
 */
export async function requestCloseTabs(tabIds: readonly string[]): Promise<boolean> {
  const tabs = tabIds.flatMap((id) => {
    const place = findTab(state, id);
    return place ? [place.tab] : [];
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
  closeTabs(tabs.map((x) => x.id));
  return true;
}

/** 워크스페이스 탭을 닫는다(그 안의 탭을 모두 닫는 것과 같아 quitItem을 모아 묻는다). */
export async function requestCloseWorkspaces(paths: readonly string[]): Promise<boolean> {
  const targets = state.workspaces.filter((w) => paths.includes(w.path));
  if (targets.length === 0) return false;
  const tabs = targets.flatMap((w) => Object.values(w.groups).flatMap((g) => g.tabs));
  const sessions = (await confirmEnabled()) ? await collectQuitLines(tabs) : [];
  if (!(await confirmClosing(sessions, await collectDiscardLines(tabs)))) return false;
  for (const w of targets) closeWorkspace(w.path);
  return true;
}

/** 시스템 폴더 고르기 창으로 워크스페이스를 연다. */
export async function pickWorkspaceFolder(): Promise<void> {
  try {
    const picked = await openDialog({ directory: true, multiple: false });
    if (typeof picked === 'string') openWorkspace(picked);
  } catch (e) {
    void toast({ kind: 'error', message: t('shell.action.failed', [errorText(e)]) });
  }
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

import * as vscode from 'vscode';
import type { CoreApi } from '../core/coreApi';
import { assetRootUri } from '../core/assetRoot';
import * as notifications from '../core/notifications';
import { migrateLegacySettings, moveViewSettings, openSettingsFile } from '../settings/config';
import { buildViewerPrompt } from '@ergane/ui/payload';
import * as output from '../log/output';
import { SessionsViewProvider } from './sessionsView';
import { MemoryPanelProvider } from './memoryPanel';
import { ProfileSection } from './profilePanel';
import { BoardViewProvider } from './boardView';
import { HtmlViewerProvider } from './viewerPanel';
import { chatPanelEvents } from './chatPanel';
import { deleteSessionCommand, renameSessionCommand, setPinnedCommand } from './sessionCommands';

/**
 * 사이드바(세션 목록·사용량 줄·Context·보드)·뷰어·설정·알림 등록(spec/03 13.1절).
 * @param settingsFile core 동작 설정 파일(개발 창은 개발 core의 것) — 'Ergane: Open Settings'가 연다.
 */
export function registerSidebar(context: vscode.ExtensionContext, api: CoreApi, settingsFile: string): void {
  const assets = assetRootUri(context.extensionUri);
  const sub = (...d: vscode.Disposable[]): number => context.subscriptions.push(...d);

  // ── 알림 ──
  notifications.init(context.globalState);
  notifications.openSidebarOnFirstRun();
  const openSettings = (): Thenable<unknown> => openSettingsFile(settingsFile);
  sub(
    api.on('notice', (n) => void notifications.showNotice(n, api, openSettings)),
    vscode.commands.registerCommand('ergane.openSettings', openSettings),
  );

  // ── 옛 VS Code 설정: 화면 설정은 새 키로, core 동작 설정은 settings.json으로(파일이 없을 때만 core가 받는다) ──
  moveViewSettings(context.globalState).catch((e: Error) => output.warn(`옛 화면 설정을 옮기지 못했다 — ${e.message}`));
  sub(
    api.onConnected(() => {
      migrateLegacySettings(api).catch((e: Error) => output.warn(`settings.migrate failed — ${e.message}`));
    }),
  );

  // ── 세션 목록 ──
  const sessionsView = new SessionsViewProvider(assets, api, context.workspaceState, {
    open: (s) => void vscode.commands.executeCommand('ergane.openSession', { sessionId: s.sessionId }),
    rename: (s) => void vscode.commands.executeCommand('ergane.renameSession', { sessionId: s.sessionId }),
    delete: (s) => void vscode.commands.executeCommand('ergane.deleteSession', { sessionId: s.sessionId }),
    setPinned: (s, pinned) => void setPinnedCommand(api, s.sessionId, pinned),
  });
  sub(
    vscode.window.registerWebviewViewProvider(SessionsViewProvider.viewType, sessionsView, {
      webviewOptions: { retainContextWhenHidden: true },
    }),
    ...sessionsView.subscribe(chatPanelEvents.event),
  );

  // ── Context(요약·기록) + 장기 기억 ──
  const profile = new ProfileSection(api);
  const memoryView = new MemoryPanelProvider(context.globalState, profile, api);
  sub(
    vscode.window.registerWebviewViewProvider(MemoryPanelProvider.viewType, memoryView, {
      webviewOptions: { retainContextWhenHidden: true },
    }),
    ...memoryView.subscribe(),
  );

  // ── 보드 ──
  const boardView = new BoardViewProvider(assets, api);
  sub(
    vscode.window.registerWebviewViewProvider(BoardViewProvider.viewType, boardView, {
      webviewOptions: { retainContextWhenHidden: true },
    }),
    ...boardView.subscribe(),
  );

  // ── HTML 뷰어: 커스텀 에디터라 탭이 곧 에디터다. 탭을 닫으면 그 뷰어를 core에서 닫는다(viewer.close). ──
  const htmlViewer = new HtmlViewerProvider(context.extensionUri, api, buildViewerPrompt);
  sub(
    vscode.window.registerCustomEditorProvider(HtmlViewerProvider.viewType, htmlViewer, {
      webviewOptions: { retainContextWhenHidden: true },
      supportsMultipleEditorsPerDocument: false,
    }),
    htmlViewer,
    vscode.commands.registerCommand('ergane.openHtmlViewer', async () => {
      const uri = vscode.window.activeTextEditor?.document.uri;
      if (!uri) return;
      // 원격은 범위 밖이다 — 웹뷰와 core가 다른 기계에서 돌아 127.0.0.1이 서로 다른 곳을 가리킨다.
      if (vscode.env.remoteName) {
        void vscode.window.showWarningMessage(
          vscode.l10n.t('Ergane: The HTML viewer is available only in local projects.'),
        );
        return;
      }
      await vscode.commands.executeCommand('vscode.openWith', uri, HtmlViewerProvider.viewType);
      await closeTabsFor(uri, 'text');
    }),
    vscode.commands.registerCommand('ergane.closeHtmlViewer', async () => {
      // activeCustomEditorId는 어느 뷰 타입인지만 알려준다. 무엇을 열고 있는지는 뷰어가 안다.
      const target = htmlViewer.activeTarget();
      if (!target) return;
      await vscode.commands.executeCommand('vscode.openWith', target.page, 'default');
      await closeTabsFor(target.uri, 'viewer');
    }),
  );

  // ── 명령 ──
  sub(
    vscode.commands.registerCommand('ergane.refresh', () => sessionsView.refreshAll()),
    vscode.commands.registerCommand('ergane.openBoard', () => vscode.commands.executeCommand('ergane.board.focus')),
    vscode.commands.registerCommand('ergane.refineMemory', () => memoryView.runRefine()),
    vscode.commands.registerCommand('ergane.resetMemory', () => memoryView.runReset()),
    vscode.commands.registerCommand('ergane.renameSession', (ref?: { sessionId: string }) => renameSessionCommand(api, ref)),
    vscode.commands.registerCommand('ergane.deleteSession', (ref?: { sessionId: string }) => deleteSessionCommand(api, ref)),
  );
}

async function closeTabsFor(uri: vscode.Uri, kind: 'text' | 'viewer'): Promise<void> {
  const key = uri.toString();
  const targets = vscode.window.tabGroups.all
    .flatMap((group) => group.tabs)
    .filter((tab) => {
      const input = tab.input;
      if (kind === 'text') return input instanceof vscode.TabInputText && input.uri.toString() === key;
      return (
        input instanceof vscode.TabInputCustom &&
        input.viewType === HtmlViewerProvider.viewType &&
        input.uri.toString() === key
      );
    });
  if (targets.length > 0) await vscode.window.tabGroups.close(targets, true);
}

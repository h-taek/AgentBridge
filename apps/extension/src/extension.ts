// 익스텐션 진입점(spec/03 13절). core에 붙는 연결을 만들고, 화면 등록 둘(세션 탭·사이드바)에 core 함수 묶음을 넘긴다.
import * as vscode from 'vscode';
import { homedir } from 'os';
import { join } from 'path';
import type { App } from '@ergane/ui/protocol';
import { CoreClient, setErrorSentence } from './core/coreClient';
import { createCoreApi } from './core/coreApi';
import { coreEndpoint, isolatedEnvironment } from './core/platform';
import { coreLocation, OLD_EXTENSION_ID, oldExtensionHoldsData, readVersion, selfInstall, spawnServe } from './core/coreInstall';
import { errorSentence, sentence } from './core/language';
import * as output from './log/output';
import { markShuttingDown, registerSessionTabs } from './views/chatPanel';
import { registerSidebar } from './views/sidebar';

export function activate(context: vscode.ExtensionContext): void {
  setErrorSentence(errorSentence);
  // 개발 창(F5)은 개발 core(~/ergane/dev)에 붙는다(spec/03 4절). ERGANE_DEV_HOME이 있으면 그 HOME에서 띄운다
  // (.vscode/launch.json — 실제 하니스 설정과 떨어진 격리 HOME).
  const dev = context.extensionMode === vscode.ExtensionMode.Development;
  const home = (dev && process.env.ERGANE_DEV_HOME) || homedir();
  const env = home === homedir() ? process.env : isolatedEnvironment(home, process.env);
  const loc = coreLocation({ home, dev, extensionPath: context.extensionPath });

  const oldMain = (): unknown => vscode.extensions.getExtension(OLD_EXTENSION_ID)?.packageJSON.main;

  const client = new CoreClient({
    sockPath: () => coreEndpoint(loc.root),
    app: detectApp(),
    appVersion: (context.extension.packageJSON as { version: string }).version,
    // 개발 core는 싣고 온 실행 파일로 바로 띄운다. self-install은 설치본 루트의 잠금과 실행 파일을 다루므로 부르지 않는다.
    install: () => {
      if (dev) return Promise.resolve('unchanged');
      if (oldExtensionHoldsData(oldMain(), home)) return Promise.resolve('old-windows');
      return selfInstall(loc.bundledExe, env);
    },
    spawnServe: () => spawnServe(dev ? loc.bundledExe : loc.installedExe, dev, env),
    confirmReplace: async (running) => {
      const replace = vscode.l10n.t('Switch to new version');
      const answer = await vscode.window.showWarningMessage(
        vscode.l10n.t('Ergane: Switch to the new version? Running sessions that will end: {0}', running),
        { modal: true },
        replace,
      );
      return answer === replace;
    },
    updateNeeded: () => {
      void vscode.window.showWarningMessage(
        vscode.l10n.t('Ergane: A newer version of Ergane core is running. Update this extension.'),
      );
    },
    // 알림은 익스텐션이 닫을 수 없다. 옮기고 나면 사라지게 진행 표시로 보인다.
    oldWindows: (gone) => {
      const title = vscode.l10n.t('Ergane: AgentBridge is still running. Update or uninstall the AgentBridge extension, then reload every open IDE window. Your data will be moved automatically.');
      void vscode.window.withProgress({ location: vscode.ProgressLocation.Notification, title }, () => gone);
    },
    failed: (e) => {
      output.error(e.message);
      void vscode.window.showErrorMessage(`Ergane: ${sentence({ code: 'core.start-failed', args: {} })}`);
    },
    log: (line) => output.log(line),
  });
  // 폴더 없는 창은 '폴더 없음' 워크스페이스를 연 창이다(spec/02 2.9절).
  const folder = vscode.workspace.workspaceFolders?.[0]?.uri.fsPath;
  client.setWorkspaces(folder ? [folder] : 'scratchpad');
  void readVersion(loc.bundledExe, env).then(
    (version) => client.start(version),
    (e: Error) => {
      output.error(e.message);
      void vscode.window.showErrorMessage(
        `Ergane: ${sentence({ code: 'core.start-failed', args: {} })}`,
      );
    },
  );

  const api = createCoreApi(client);
  // 업데이트 안내(spec/02 2.10절): 붙을 때마다 묻고, core가 이 화면 종류에 아직 안 보인 안내를 줄 때만 미리보기 탭으로 연다.
  context.subscriptions.push(
    api.onConnected(() => {
      api.whatsNew
        .take({ locale: vscode.env.language })
        .then((r) => {
          if (r.path) void vscode.commands.executeCommand('markdown.showPreview', vscode.Uri.file(r.path));
        })
        .catch((e: unknown) => output.warn(`업데이트 안내를 받지 못했다: ${String(e)}`));
    }),
  );
  // 보드에서 연 세션을 어느 창에 보낼지 core가 고르는 근거(spec/03 5.3절).
  const sendFocus = () => {
    if (vscode.window.state.focused) api.host.focus({}).catch(() => { /* 붙지 못했으면 다시 붙을 때 보낸다 */ });
  };
  context.subscriptions.push(
    vscode.window.onDidChangeWindowState((s) => {
      if (s.focused) sendFocus();
    }),
    api.onConnected(sendFocus),
    { dispose: () => client.dispose() },
    output.getOutputChannel(),
  );

  registerSessionTabs(context, api, oldMain() === undefined);
  registerSidebar(context, api, join(loc.root, 'settings.json'));
}

// 창이 내려가는 중이다. 이때 닫히는 세션 탭에는 닫기 확인을 띄우지 않는다(연결이 끊기며 core가 뗀다).
export function deactivate(): void {
  markShuttingDown();
}

function detectApp(): App {
  const name = vscode.env.appName.toLowerCase();
  if (name.includes('antigravity')) return 'antigravity';
  if (name.includes('cursor')) return 'cursor';
  return 'vscode';
}

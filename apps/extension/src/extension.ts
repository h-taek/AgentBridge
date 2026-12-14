import * as vscode from 'vscode';
import { basename, dirname } from 'path';
import type { SpawnOptions } from './pty/types';
import * as claudeAdapter from './core/cliAdapter/claudeAdapter';
import * as codexAdapter from './core/cliAdapter/codexAdapter';
import * as agyAdapter from './core/cliAdapter/agyAdapter';
import * as workspaceStore from './core/workspaceStore';
import { setWorkspaceReady } from './core/workspaceReady';
import {
  installBinToCanonicalPath,
  installDevCli,
  createSessionFileWatcher,
  startHostRequestHandler,
  HOST_PING,
  HOST_MEMORY_WRITE,
  HOST_AGENT_MODELS,
  HOST_SESSION_REVEAL,
  HOST_SESSION_TITLE,
  readOwner,
  isOwnerAlive,
  writeWindowMarker,
  removeWindowMarker,
  modelScoresPath,
  applyMemoryWrite,
  parseMemoryWriteRequest,
  getStorageRoot,
  migrateLegacyGlobalIfNeeded,
  renderReceipt,
  resolveTreePath,
  worktreeExists,
  takeOverRenamedWorkspace,
  readFolderMark,
  backfillFolderMarks,
  syncFolderMark,
  repairWorktrees,
  resolveProjectProfileKey,
  resolveProjectProfileId,
  adoptPathKeyedProject,
  recordProjectWorkspace,
  getGlobalDir,
  migrateLegacyMemory,
  projectsRoot,
  sweepOldReplayLogs,
  type SpawnExtras,
} from '@agentbridge/core';
import { initializeCore, getBundledHelperPath, getBundledCliPath, getWorkspaceStore, getCoreEnvProbe, getLogger, isDevMode } from './core/coreInstances';
import * as output from './log/output';
import { MemoryPanelProvider } from './views/memoryPanel';
import { ProfileSection } from './views/profilePanel';
import { SessionsViewProvider } from './views/sessionsView';
import { BoardViewProvider, openClosedSession } from './views/boardView';
import { createUsageStore } from './core/usage/usageStore';
import { createModelsHandler } from './core/modelLookup';
import { fetchUsage, systemFetch } from './core/usage/fetchUsage';
import { systemCredentialIO } from './core/usage/credentials';
import { createTokenRefresher, systemRefreshRunner } from './core/usage/refreshToken';
import { rowKindOf, childSessions, planDeleteConfirm } from './views/sessionTreeModel';
import { ChatPanel, getActivePanel, getAllPanels, chatPanelEvents, updateSessionTabTitle, markShuttingDown } from './views/chatPanel';
import { HtmlViewerProvider } from './views/viewerPanel';
import { compactionEvents } from './core/compactionScheduler';
import { registerSession, markSessionClosed, markSessionActive, markSessionOpened, deleteSession, reclaimPendingModelSessionId } from './core/sessionRegistry';
import { initSessionNaming, createHarnessNameOps, renameSession, flushPendingTitle } from './core/sessionNaming';
import { registerConfigWatcher } from './settings/config';
import * as notifications from './core/notifications';
import { assetRootUri } from './core/assetRoot';
import {
  initSubagents,
  subagentHostHandlers,
  cleanupOne,
  cleanupChildrenOf,
  sweepOrphanTrees,
} from './core/subagents';
import { CLI_DISPLAY_NAME, type CliKind } from './shared/types';
import { getSessions, type SessionMeta } from './core/sessionRegistry';

interface ModelChoice extends vscode.QuickPickItem {
  model: CliKind;
}

// 이 창이 쓴 창 표시가 있는 워크스페이스 폴더. deactivate가 지운다.
let windowMarkerDir: string | null = null;

const MODEL_CHOICES: ModelChoice[] = [
  { label: 'Claude', description: 'Anthropic Claude Code', model: 'claude' },
  { label: 'Codex', description: 'OpenAI Codex CLI', model: 'codex' },
  { label: 'Antigravity', description: 'Antigravity CLI', model: 'agy' },
];

function checkAvailability(model: CliKind): { found: boolean; name: string } {
  switch (model) {
    case 'claude': return { ...claudeAdapter.isAvailable(), name: 'claude' };
    case 'codex': return { ...codexAdapter.isAvailable(), name: 'codex' };
    case 'agy': return { ...agyAdapter.isAvailable(), name: 'agy' };
  }
}

async function buildOpts(
  model: CliKind,
  cwd: string,
  workspaceId: string,
  resumeSessionId?: string,
  resumeModelSessionId?: string,
  extras?: SpawnExtras,
): Promise<SpawnOptions> {
  switch (model) {
    case 'claude': return claudeAdapter.buildSpawnOptions(cwd, workspaceId, resumeSessionId, extras);
    case 'codex': return codexAdapter.buildSpawnOptions(cwd, workspaceId, resumeSessionId, resumeModelSessionId, extras);
    case 'agy': return agyAdapter.buildSpawnOptions(cwd, workspaceId, resumeSessionId, resumeModelSessionId, extras);
  }
}

// 세션을 다시 열 때(목록에서 열기·창 리로드 복원) 두 경로가 같은 기동 옵션을 만든다 (0.8.0).
// 격리 서브의 worktree가 남아 있으면 거기서 열고, 부모 세션 id와 지정된 모델·effort를 되돌려
// 턴 기록과 하니스 인자가 처음 띄웠을 때와 같아지게 한다. 첫 프롬프트는 넘기지 않는다.
export async function buildReopenOptions(
  params: {
    model: CliKind;
    workspaceId: string;
    sessionId: string;
    defaultCwd: string;
    modelSessionId?: string;
    meta?: Pick<SessionMeta, 'agentName' | 'parentSessionId' | 'subModel' | 'subEffort' | 'name'>;
  },
  deps: {
    getWorkspacePath: (workspaceId: string) => string;
    buildOpts: typeof buildOpts;
  } = {
    getWorkspacePath: workspaceStore.getWorkspacePath,
    buildOpts,
  },
): Promise<SpawnOptions> {
  const { model, workspaceId, sessionId, defaultCwd, modelSessionId, meta } = params;
  let cwd = defaultCwd;
  if (meta?.agentName) {
    const treePath = resolveTreePath(deps.getWorkspacePath(workspaceId), meta.agentName);
    if (await worktreeExists(treePath)) cwd = treePath;
  }
  const extras: SpawnExtras = {
    ...(meta?.parentSessionId ? { parentSessionId: meta.parentSessionId } : {}),
    ...(meta?.subModel ? { subModel: meta.subModel } : {}),
    ...(meta?.subEffort ? { subEffort: meta.subEffort } : {}),
  };
  const opts = await deps.buildOpts(model, cwd, workspaceId, sessionId, modelSessionId, extras);
  if (meta?.name) opts.terminalName = meta.name; // 탭 제목 = 세션 이름(트리와 일치; 이름 없으면 모델명)
  return opts;
}

export function activate(context: vscode.ExtensionContext) {
  output.log('AgentBridge activating');

  // 코어 인스턴스 셋업 — workspaceStore, envProbe, hookInstaller, sessionRegistry,
  // cliAdapter, compactionScheduler 등 모든 코어 팩토리 인스턴스를 한 번에 초기화.
  initializeCore(context);

  // 옛 저장소(~/.agentbridge)의 장기 메모리를 새 저장소로 한 번 복사 (0.5.0 B-1).
  // 옛 폴더는 지우지 않는다. 실패해도 익스텐션 동작에는 지장 없다.
  try {
    const migrated = migrateLegacyGlobalIfNeeded({ logger: getLogger() });
    if (migrated === 'copied') output.log('옛 저장소의 장기 메모리를 새 저장소로 복사했다');
  } catch (err) {
    output.warn(`장기 메모리 이전 실패: ${String(err)}`);
  }

  // hook helper와 에이전트용 CLI를 <저장소 루트>/bin/에 설치 (V-12 — canonical 경로).
  // 실패해도 익스텐션 동작에는 지장 없음 (훅·CLI만 비활성) — 로그만 남김.
  void installBinToCanonicalPath(
    getBundledHelperPath(),
    getWorkspaceStore().getGlobalStoragePath(),
    'helper',
    getLogger(),
  ).catch((err) => output.warn(`helper 설치 실패: ${String(err)}`));
  // 개발 모드(F5) 창은 CLI를 dev-bin에 깔고 공용 bin의 CLI는 건드리지 않는다 (0.10.0). 공용 CLI는
  // 설치본 창들이 함께 쓰므로, 개발본이 덮으면 설치본 창이 새 CLI의 요청을 알아보지 못한다.
  void (isDevMode()
    ? installDevCli(getBundledCliPath(), getWorkspaceStore().getGlobalStoragePath(), getLogger())
    : installBinToCanonicalPath(getBundledCliPath(), getWorkspaceStore().getGlobalStoragePath(), 'cli', getLogger())
  ).catch((err) => output.warn(`CLI 설치 실패: ${String(err)}`));

  workspaceStore.init(context.globalStorageUri.fsPath);

  const folderUri = vscode.workspace.workspaceFolders?.[0]?.uri;

  // 이름이 바뀐 폴더 이어받기 → 누락된 폴더 표지 채우기 → 현재 폴더 표지 덮기.
  // 첫 getOrCreateWorkspaceId 전에 끝나야 빈 새 워크스페이스가 생기거나 충돌이 나지 않는다.
  // 이어받기가 실패해도 익스텐션 기동은 막지 않고 출력 로그에만 남긴다.
  const workspaceReady: Promise<void> = (async () => {
    const store = getWorkspaceStore();
    const storageRoot = store.getGlobalStoragePath();
    if (folderUri) {
      try {
        const res = await takeOverRenamedWorkspace(storageRoot, folderUri.fsPath, {
          listWorkspaces: () => store.listWorkspaces(),
          readFolderMark,
          repairWorktrees,
          resolveProjectProfileId: (cwd) => resolveProjectProfileKey(cwd, { logger: getLogger() }),
          log: (line) => output.log(line),
        });
        if (res.kind === 'failed') {
          output.warn(`워크스페이스 이어받기 실패 (${res.step}): ${res.error}`);
        }
      } catch (err) {
        output.warn(`워크스페이스 이어받기 오류: ${String(err)}`);
      }
    }

    try {
      await backfillFolderMarks(store);
    } catch (err) {
      output.warn(`폴더 표지 채우기 실패: ${String(err)}`);
    }

    if (folderUri) {
      try {
        const wid = workspaceStore.getOrCreateWorkspaceId(folderUri.fsPath);
        await syncFolderMark(store, wid, folderUri.fsPath);
      } catch (err) {
        output.warn(`워크스페이스 표지 갱신 실패: ${String(err)}`);
      }

      // 프로젝트 지식 폴더에 이 저장소 경로를 적는다(정리 스킬이 저장소와 대조하는 길).
      // 경로 키 폴더 이전이 먼저여야 한다 — 거꾸로면 remote 키 폴더가 먼저 생겨 이전이 막힌다.
      try {
        const logger = getLogger();
        const globalDir = getGlobalDir();
        const projectId = await resolveProjectProfileId(folderUri.fsPath, { logger });
        adoptPathKeyedProject(projectsRoot(globalDir), folderUri.fsPath, projectId, logger);
        await recordProjectWorkspace(globalDir, projectId, folderUri.fsPath);
      } catch (err) {
        output.warn(`프로젝트 지식 폴더에 저장소 경로 기록 실패: ${String(err)}`);
      }
    }
  })();
  setWorkspaceReady(workspaceReady);

  // 열린 창 보드가 이 창을 알아보는 표시 (0.10.0). 이어받기가 끝난 뒤, 폴더가 있는 창만 쓴다.
  // 다시 불러온 창은 pid와 시각이 새로 찍혀 보드 맨 뒤로 간다.
  const windowMarkerReady: Promise<void> = folderUri
    ? workspaceReady
        .then(async () => {
          const wid = workspaceStore.getOrCreateWorkspaceId(folderUri.fsPath);
          windowMarkerDir = getWorkspaceStore().getWorkspacePath(wid);
          await writeWindowMarker(windowMarkerDir, folderUri.fsPath);
        })
        .catch((err) => output.warn(`창 표시 쓰기 실패: ${String(err)}`))
    : Promise.resolve();

  // 7일 넘은 화면 기록 정리 (0.8.0 spec/09). 이어받기 뒤, 열린 폴더와 상관없이 한 번 돈다.
  // 기다리지 않고 결과는 출력 로그에만 남긴다.
  void workspaceReady
    .then(() => sweepOldReplayLogs(getWorkspaceStore().getGlobalStoragePath(), Date.now()))
    .then(({ removed, bytes, failed }) => {
      if (removed > 0) output.log(`화면 기록 정리: ${removed}개, ${(bytes / 1024 / 1024).toFixed(1)}MB`);
      for (const p of failed) output.warn(`화면 기록 정리 실패: ${p}`);
    })
    .catch((err) => output.warn(`화면 기록 정리 오류: ${String(err)}`));

  // activate 시점엔 어떤 panel도 안 열려있음 — 모든 세션 active 플래그 초기화.
  // 이후 ChatPanel.create가 markSessionActive로 갱신.
  // (세션 목록 뷰는 아래에서 생성되므로, reset 완료 후 closure 통해 refresh.)
  let pendingResetDone: Promise<void> | null = null;
  if (folderUri) {
    pendingResetDone = workspaceReady
      .then(() => {
        const wid = workspaceStore.getOrCreateWorkspaceId(folderUri.fsPath);
        return import('./core/sessionRegistry').then((m) => m.resetAllSessionsActive(wid));
      })
      .catch(() => { /* noop */ });
  }

  // attachment 정리 — 1시간 이상 된 파일 제거 + 구버전이 프로젝트에 만든 폴더 제거 (fire-and-forget).
  void import('./core/attachmentStore')
    .then(async (m) => {
      const folder = vscode.workspace.workspaceFolders?.[0]?.uri;
      if (!folder) return;
      await m.cleanupStaleAttachments();
      await m.cleanupLegacyProjectFolder(folder.fsPath);
    })
    .catch(() => { /* noop */ });
  registerConfigWatcher(context);
  notifications.init(context.globalState);
  notifications.notifyFirstRun();

  // 옛 형식 기억을 새 형식으로 옮긴다 (0.11.0 spec/02 §6). 실패해도 익스텐션은 계속 뜬다 —
  // 백업은 남고, 옛 파일은 새 형식 읽기에서 빠질 뿐이다.
  const memoryMigrated = migrateLegacyMemory(getGlobalDir())
    .then((r) => {
      if (r.migrated > 0) output.log(`memory: ${r.migrated}건을 새 형식으로 옮겼다 (백업 ${r.backupDir})`);
    })
    .catch((err) => output.warn(`memory: 마이그레이션 실패 — ${err instanceof Error ? err.message : String(err)}`));

  // --- 장기 메모리 구역 (기억 목록) ---
  const profileProvider = new ProfileSection();

  // --- Memory Panel (WebviewView) — 장기 메모리 구역을 안에 품는다 ---
  const memoryProvider = new MemoryPanelProvider(context.globalState, profileProvider);
  context.subscriptions.push(
    vscode.window.registerWebviewViewProvider(
      MemoryPanelProvider.viewType,
      memoryProvider,
      { webviewOptions: { retainContextWhenHidden: true } },
    ),
  );

  compactionEvents.on('ir:updated', () => {
    output.log('extension: ir:updated event received');
    memoryProvider.notifyIRUpdated();
  });
  compactionEvents.on('turns:updated', () => {
    output.log('extension: turns:updated event received');
    memoryProvider.notifyIRUpdated();
  });
  // hook 활성/비활성 상태 변화 → Memory 패널 배지 갱신.
  void import('./core/hookStatusStore').then(m => {
    m.hookStatusEvents.on('changed', () => {
      output.log('extension: hookStatus changed event received');
      memoryProvider.notifyIRUpdated();
    });
  });

  // --- 사용량 줄 (WebviewView) — Sessions 위에 한 줄 ---
  // 스냅샷은 이 프로세스 메모리에만 산다. 디스크에 쓰지 않고 응답 원문을 남기지 않는다.
  const tokenRefresher = createTokenRefresher(systemRefreshRunner());
  const usageStore = createUsageStore({
    now: () => Date.now(),
    fetchOne: (cli) =>
      fetchUsage(cli, {
        io: systemCredentialIO(),
        fetchFn: systemFetch,
        refresh: (target) => tokenRefresher.refresh(target),
        now: () => Date.now(),
      }),
    schedule: (fn, ms) => {
      const timer = setInterval(fn, ms);
      return () => clearInterval(timer);
    },
  });
  // --- Sessions (WebviewView) — 사용량 줄을 헤더 바로 아래 한 줄로 품는다 ---
  // 에셋은 확장 루트 한 겹 아래에 있다(assetRoot). 세션 아이콘과 채팅 웹뷰가 그 자리를 쓴다.
  const assets = assetRootUri(context.extensionUri);
  const sessionsView = new SessionsViewProvider(assets, usageStore, context.workspaceState, {
    open: (session) => { void vscode.commands.executeCommand('agentbridge.openSession', session); },
    rename: (session) => { void vscode.commands.executeCommand('agentbridge.renameSession', session); },
    delete: (session) => { void vscode.commands.executeCommand('agentbridge.deleteSession', session); },
  });
  usageStore.onChange(() => sessionsView.renderUsage());
  usageStore.start();
  context.subscriptions.push(
    vscode.window.registerWebviewViewProvider(SessionsViewProvider.viewType, sessionsView, {
      webviewOptions: { retainContextWhenHidden: true },
    }),
    vscode.commands.registerCommand('agentbridge.refresh', async () => {
      await workspaceReady;
      await Promise.all([usageStore.refresh({ force: true }), sessionsView.refresh()]);
    }),
    new vscode.Disposable(() => usageStore.dispose()),
  );
  context.subscriptions.push(
    vscode.commands.registerCommand('agentbridge.openBoard', () =>
      vscode.commands.executeCommand('agentbridge.board.focus'),
    ),
  );

  // --- 열린 창 보드 (WebviewView, 오른쪽 사이드바) — 보이는 동안만 읽는다 (0.10.0) ---
  // 보드에서 이 창 세션의 이름을 고치면 왼쪽 목록에서 고친 것과 같이 탭 제목과 목록을 갱신한다.
  const boardView = new BoardViewProvider(assets, (sessionId, name) => {
    updateSessionTabTitle(sessionId, name);
    void sessionsView.refresh();
  });
  context.subscriptions.push(
    vscode.window.registerWebviewViewProvider(BoardViewProvider.viewType, boardView),
    boardView,
  );

  // reset이 비동기로 끝나면 목록 다시 그리기 — race 회피.
  if (pendingResetDone) {
    void pendingResetDone.then(() => sessionsView.refresh());
  }

  // 채팅 탭이 활성화되면 사이드 패널 선택 동기화. 단, AgentBridge 사이드바가 이미 보이는
  // 상태일 때만 — 다른 사이드바(Explorer 등)를 쓰는 사용자의 화면을 뺏지 않기 위함이다.
  chatPanelEvents.event(async ({ sessionId }) => {
    await workspaceReady;
    // 완료 표시는 여기서 끈다 — 탭을 열어봤다는 사실이 곧 "확인했다"는 사실이다(B-2).
    // 사이드바가 안 보이는 상태에서도 열람 시각은 남겨야 다음에 볼 때 정정돼 있다.
    const folderUri = vscode.workspace.workspaceFolders?.[0]?.uri;
    if (folderUri) {
      const wid = workspaceStore.getOrCreateWorkspaceId(folderUri.fsPath);
      await markSessionOpened(wid, sessionId);
    }

    if (!sessionsView.visible) return;
    await sessionsView.refresh();
    sessionsView.select(sessionId);
  });

  // 이어받기(프로젝트 기억 이전 포함) 뒤에 목록과 감시를 시작한다.
  void Promise.all([workspaceReady, memoryMigrated]).then(() => {
    profileProvider.refresh();
    profileProvider.startWatching();
  });

  // 공유 저장소 실시간 동기화 — 다른 앱(데스크탑/다른 호스트)이 workspace.json(세션 목록) 또는
  // owner.json(소유)을 바꾸면 세션 트리를 다시 그린다. 데스크탑과 같은 core 워처를 끌어 쓴다.
  // fs.watch는 즉시성, 폴링(4s)은 패키지/원격 환경에서 watch 누락 시의 안전망.
  const storageWatcher = createSessionFileWatcher({
    root: getStorageRoot(),
    filenames: ['workspace.json', 'owner.json'],
    onChange: () => { void sessionsView.refresh(); },
    logger: { warn: (m, e) => output.warn(`${m} ${e ? String(e) : ''}`) },
  });
  // 상태(진행 중/완료/모름)가 이 주기를 탄다. 값이 안 바뀌었으면 refresh하지 않는다 —
  // 4초마다 전체 리렌더하면 선택 상태가 흔들린다.
  const storagePoll = setInterval(() => { void sessionsView.refreshIfChanged(); }, 4000);

  // 에이전트용 CLI가 우리에게 넘기는 요청을 집는다 (0.5.0 B-5). 우리가 소유한 세션의 것만
  // 집는다. 이 단계의 종류는 배선 확인 하나이고, PTY를 만지는 넷은 4단계에서 붙는다.
  const hostRequests = startHostRequestHandler({
    storageRoot: getStorageRoot(),
    // 우리가 쥔 세션의 요청을 집는다. 쥔 창이 없는 세션(탭이 닫힌 세션)은 그 워크스페이스를 연
    // 이 창이 집는다 — 다른 창 보드에서 닫힌 카드를 누른 경우다 (0.10.0).
    ownsSession: async (sessionDir) => {
      const owner = await readOwner(sessionDir);
      if (owner && isOwnerAlive(owner)) return owner.pid === process.pid;
      return windowMarkerDir !== null && dirname(dirname(sessionDir)) === windowMarkerDir;
    },
    handlers: {
      [HOST_PING]: () => `호스트 응답 — extension pid ${process.pid}`,
      // 보드에서 다른 창의 세션을 눌렀을 때 (0.10.0). 탭이 있으면 앞으로 가져오고, 닫힌 세션이면 연다.
      [HOST_SESSION_REVEAL]: async (_req, sessionDir) => {
        const sessionId = basename(sessionDir);
        const panel = getActivePanel(sessionId);
        if (panel) {
          panel.reveal();
          return 'ok';
        }
        return (await openClosedSession(basename(dirname(dirname(sessionDir))), sessionId)) ? 'opened' : '세션 없음';
      },
      // 다른 창 보드에서 이 창 세션의 이름을 고쳤을 때 (0.10.0). 이름은 이미 저장돼 있어 화면만 고친다.
      [HOST_SESSION_TITLE]: (req, sessionDir) => {
        const name = (req.payload as { name?: unknown } | undefined)?.name;
        if (typeof name !== 'string' || !name) return '이름 없음';
        updateSessionTabTitle(basename(sessionDir), name);
        void sessionsView.refresh();
        // 하니스에 넣는 것은 그 세션을 쥔 이 창이 한다 — 켜진 하니스 프로세스가 이 창에 있다.
        void flushPendingTitle(basename(dirname(dirname(sessionDir))), basename(sessionDir));
        return 'ok';
      },
      // 모델이 남기는 기억. 쓰는 주체가 화면을 쥔 쪽이라 쓰는 순간이 곧 갱신하는 순간이다.
      [HOST_MEMORY_WRITE]: async (req) => {
        const out = await applyMemoryWrite(getStorageRoot(), parseMemoryWriteRequest(req.payload));
        profileProvider.refresh();
        return out;
      },
      // PTY를 만지는 넷 (0.5.0 W3). 본체는 subagents.ts에 있다.
      ...subagentHostHandlers,
      // 모델 목록에 사이드바 사용량과 모델표 파일을 함께 싣는다. 사용량은 부를 때마다 다시 받는다
      // (저장소가 60초 안에 받은 값은 다시 받지 않는다).
      [HOST_AGENT_MODELS]: createModelsHandler({
        usage: () => usageStore.getAll(),
        refreshUsage: () => usageStore.refresh(),
        scoresFile: () => modelScoresPath(getStorageRoot()),
      }),
    },
    logger: getLogger(),
  });
  // 이 창이 뜨기 전에 놓인 요청을 집는다 — 창이 없던 워크스페이스의 보드 카드를 누르면 이 창이 새로
  // 열리고, 요청은 그보다 먼저 놓인다. 닫힌 세션을 집는 기준이 창 표시라 표시를 쓴 뒤에 훑는다.
  void windowMarkerReady.then(() => hostRequests.drainNow());

  context.subscriptions.push({
    dispose: () => {
      profileProvider.dispose();
      storageWatcher.stop();
      hostRequests.stop();
      clearInterval(storagePoll);
    },
  });

  // --- Helper: open chat panel for a session ---
  // preserveFocus는 서브 탭에서만 참이다. 메인이 명령을 부른 결과로 뜨는 탭이라 사용자가 보고
  // 있던 자리에서 커서를 뺏지 않는다 (0.5.0 B-6).
  async function openChatPanel(opts: SpawnOptions, workspaceId: string, preserveFocus = false): Promise<void> {
    const chat = await ChatPanel.create(assets, opts, preserveFocus);
    chat.onDispose(async () => {
      await markSessionClosed(workspaceId, opts.sessionId!);
      void sessionsView.refresh();
    });
  }

  // 프로젝트를 열 때 고아 worktree를 훑는다 (0.5.0 B-7 정리 시점 셋째). 레코드가 아예 없는
  // 폴더만 지운다 — 앱이 비정상 종료해 레코드를 못 쓴 흔적이다. 알릴 상대가 없던 시점의 일이라
  // 지금 알린다. 훑는 것은 이 프로젝트의 trees/ 하나뿐이고 다른 프로젝트는 훑지 않는다.
  // 이어받기·worktree repair가 끝난 뒤에 돌아야 끊긴 worktree를 고아로 오인하지 않는다.
  void (async () => {
    await workspaceReady;
    const folderUri = vscode.workspace.workspaceFolders?.[0]?.uri;
    if (!folderUri) return;
    try {
      const wid = workspaceStore.getOrCreateWorkspaceId(folderUri.fsPath);
      const swept = await sweepOrphanTrees(wid);
      if (swept.length > 0) {
        output.log(`고아 worktree 정리: ${swept.join(', ')}`);
        void vscode.window.showInformationMessage(
          vscode.l10n.t('AgentBridge cleaned up {0} leftover sub-agent worktree(s): {1}', swept.length, swept.join(', ')),
        );
      }
    } catch (err) {
      output.warn(`고아 스캔 실패: ${String(err)}`);
    }
  })();

  // 세션 이름 흐름 (0.11.0 spec/03). 하니스와 주고받는 일과 화면 갱신을 붙인다.
  initSessionNaming({
    store: getWorkspaceStore(),
    ops: createHarnessNameOps(getCoreEnvProbe()),
    liveProcess: (sessionId) => getActivePanel(sessionId)?.harnessProcess(),
    onTitleChanged: (session, title) => {
      updateSessionTabTitle(session.sessionId, title ?? CLI_DISPLAY_NAME[session.model]);
      void sessionsView.refresh();
    },
    warn: (message) => {
      void vscode.window.showWarningMessage(vscode.l10n.t('Could not rename the session in the harness: {0}', message));
    },
  });

  // 서브에이전트 스폰은 위 배선을 그대로 쓴다 — 어느 경로로 뜬 세션이든 닫힘 처리가 같아야 한다.
  initSubagents({
    buildOpts,
    openPanel: (opts, workspaceId, preserveFocus) => openChatPanel(opts, workspaceId, preserveFocus),
    refreshTree: () => { void sessionsView.refresh(); },
    isAvailable: (model) => checkAvailability(model).found,
  });

  // --- Commands ---
  const newSession = vscode.commands.registerCommand('agentbridge.newSession', async () => {
    const picked = await vscode.window.showQuickPick<ModelChoice>(
      MODEL_CHOICES,
      { placeHolder: vscode.l10n.t('Select a model to start') },
    );
    if (!picked) return;

    const model = picked.model;
    const availability = checkAvailability(model);
    if (!availability.found) {
      notifications.notifyCliNotFound(availability.name);
      return;
    }

    const folderUri = vscode.workspace.workspaceFolders?.[0]?.uri;
    if (!folderUri) {
      vscode.window.showWarningMessage(vscode.l10n.t('AgentBridge: Open a workspace folder first.'));
      return;
    }
    await workspaceReady;
    const cwd = folderUri.fsPath;
    const workspaceId = workspaceStore.getOrCreateWorkspaceId(cwd);

    const opts = await buildOpts(model, cwd, workspaceId);
    output.log(`New session [${model}]: ${opts.terminalName} cwd=${cwd} workspaceId=${workspaceId}`);

    await registerSession(workspaceId, opts.sessionId!, model);
    void sessionsView.refresh();

    if (model === 'codex') notifications.notifyCodexHooksTrust();

    await openChatPanel(opts, workspaceId);
  });

  const openSessionCmd = vscode.commands.registerCommand('agentbridge.openSession', async (session: SessionMeta) => {
    const existing = getActivePanel(session.sessionId);
    if (existing) {
      existing.reveal();
      return;
    }

    const folderUri = vscode.workspace.workspaceFolders?.[0]?.uri;
    if (!folderUri) {
      vscode.window.showWarningMessage(vscode.l10n.t('AgentBridge: Open a workspace folder first.'));
      return;
    }

    const availability = checkAvailability(session.model);
    if (!availability.found) {
      notifications.notifyCliNotFound(availability.name);
      return;
    }

    await workspaceReady;
    const modelSessionId = await reclaimPendingModelSessionId(session);
    const opts = await buildReopenOptions({
      model: session.model,
      workspaceId: session.workspaceId,
      sessionId: session.sessionId,
      defaultCwd: folderUri.fsPath,
      modelSessionId,
      meta: session,
    });
    await markSessionActive(session.workspaceId, session.sessionId);
    void sessionsView.refresh();
    await openChatPanel(opts, session.workspaceId);
  });

  const selectSessionCmd = vscode.commands.registerCommand('agentbridge.selectSession', async () => {
    const folderUri = vscode.workspace.workspaceFolders?.[0]?.uri;
    if (!folderUri) {
      vscode.window.showWarningMessage(vscode.l10n.t('AgentBridge: Open a workspace folder first.'));
      return;
    }
    await workspaceReady;
    const cwd = folderUri.fsPath;
    const wid = workspaceStore.getOrCreateWorkspaceId(cwd);
    const sessions = await getSessions(wid);
    if (sessions.length === 0) {
      vscode.window.showInformationMessage(vscode.l10n.t('No sessions yet. Create one first.'));
      return;
    }

    interface SessionChoice extends vscode.QuickPickItem { session: SessionMeta }
    const items: SessionChoice[] = sessions.map(s => ({
      label: s.name,
      description: `${CLI_DISPLAY_NAME[s.model]} · ${s.active ? 'active' : timeAgo(s.lastActiveAt)}`,
      session: s,
    }));

    const picked = await vscode.window.showQuickPick(items, { placeHolder: vscode.l10n.t('Select a session') });
    if (!picked) return;
    vscode.commands.executeCommand('agentbridge.openSession', picked.session);
  });

  const refineCmd = vscode.commands.registerCommand('agentbridge.refineMemory', async () => {
    await memoryProvider.runRefine();
  });

  const resetCmd = vscode.commands.registerCommand('agentbridge.resetMemory', async () => {
    await memoryProvider.runReset();
  });

  const renameCmd = vscode.commands.registerCommand('agentbridge.renameSession', async (session?: SessionMeta) => {
    if (!session) return;
    const newName = await vscode.window.showInputBox({
      prompt: vscode.l10n.t('Session name'),
      value: session.name,
    });
    if (newName === undefined || !newName.trim()) return;
    updateSessionTabTitle(session.sessionId, newName);
    await renameSession(session.workspaceId, session.sessionId, newName);
    void sessionsView.refresh();
  });

  const deleteCmd = vscode.commands.registerCommand('agentbridge.deleteSession', async (session?: SessionMeta) => {
    if (!session) return;

    // 확인 문구를 행 종류에 맞춘다(0.5.0 W5, B-3) — 메인 행은 아래 서브 개수·이름을 함께 낸다.
    // 서브 삭제의 영수증 항목(worktree·브랜치·변경 파일 수)은 정리(B-7)가 생기는 단계의 몫이라
    // 여기서는 레코드가 지워진다는 사실만 알린다.
    const allSessions = await getSessions(session.workspaceId);
    const rowKind = rowKindOf(session, allSessions);
    const children = childSessions(allSessions, session.sessionId);
    const plan = planDeleteConfirm(rowKind, children);

    let message: string;
    if (plan.kind === 'subsession') {
      message = vscode.l10n.t(
        'Delete sub-session "{0}"? Its record and conversation log are removed.',
        session.name,
      );
    } else if (plan.childCount === 0) {
      message = vscode.l10n.t('Delete session "{0}"?', session.name);
    } else if (plan.childCount === 1) {
      message = vscode.l10n.t(
        'Delete session "{0}"? Its sub-session "{1}" will also be removed.',
        session.name, plan.childNames[0],
      );
    } else {
      message = vscode.l10n.t(
        'Delete session "{0}"? Its {1} sub-sessions ({2}) will also be removed.',
        session.name, plan.childCount, plan.childNames.join(', '),
      );
    }

    const answer = await vscode.window.showWarningMessage(
      message,
      { modal: true },
      vscode.l10n.t('Delete'),
    );
    if (answer !== vscode.l10n.t('Delete')) return;

    // 서브를 지울 때는 레코드만 지우는 것이 아니라 정리를 탄다 — worktree와 브랜치가 함께
    // 사라지고 영수증이 나온다 (0.5.0 B-7). 어느 경로로 지우든 결과가 같아야 하므로
    // `agent close`와 같은 함수로 들어간다.
    const receipts = plan.kind === 'subsession'
      ? [await cleanupOne(session.workspaceId, session.sessionId, session.agentName ?? '')]
      : await cleanupChildrenOf(session.workspaceId, session.sessionId);

    const activePanel = getActivePanel(session.sessionId);
    if (activePanel) {
      activePanel.markDeleted();
      activePanel.dispose();
    }
    await deleteSession(session.workspaceId, session.sessionId);
    void sessionsView.refresh();

    // 영수증은 무엇이 사라졌고 어떻게 되살리는지를 담는다. 강제로 지워도 커밋은 남으므로
    // 사용자가 되살릴 수 있어야 한다.
    const shown = receipts.filter((r) => r.isolated || !r.ok);
    if (shown.length > 0) {
      void vscode.window.showInformationMessage(shown.map(renderReceipt).join('\n'), { modal: false });
    }
  });

  // 탭 머리 아이콘의 고르기 창은 모델 셋 아래에 '보드 열기'를 둔다 (0.10.0). 왼쪽 목록 머리에는
  // 보드 열기 버튼이 따로 있어 ＋의 창(agentbridge.newSession)에는 넣지 않는다.
  const newSessionFromTab = vscode.commands.registerCommand('agentbridge.newSessionFromTab', async () => {
    const openBoard: vscode.QuickPickItem = { label: `$(robot) ${vscode.l10n.t('Open Board')}` };
    const picked = await vscode.window.showQuickPick<ModelChoice | vscode.QuickPickItem>(
      [...MODEL_CHOICES, { label: '', kind: vscode.QuickPickItemKind.Separator }, openBoard],
      { placeHolder: vscode.l10n.t('Select a model to start') },
    );
    if (!picked) return;
    if (picked === openBoard) {
      void vscode.commands.executeCommand('agentbridge.openBoard');
      return;
    }
    void vscode.commands.executeCommand('agentbridge.newSessionWithModel', (picked as ModelChoice).model);
  });

  const newSessionWithModel = vscode.commands.registerCommand('agentbridge.newSessionWithModel', async (model: CliKind) => {
    const availability = checkAvailability(model);
    if (!availability.found) {
      notifications.notifyCliNotFound(availability.name);
      return;
    }

    const folderUri = vscode.workspace.workspaceFolders?.[0]?.uri;
    if (!folderUri) {
      vscode.window.showWarningMessage(vscode.l10n.t('AgentBridge: Open a workspace folder first.'));
      return;
    }
    await workspaceReady;
    const cwd = folderUri.fsPath;
    const workspaceId = workspaceStore.getOrCreateWorkspaceId(cwd);

    const opts = await buildOpts(model, cwd, workspaceId);
    output.log(`New session [${model}]: ${opts.terminalName} cwd=${cwd} workspaceId=${workspaceId}`);

    await registerSession(workspaceId, opts.sessionId!, model);
    void sessionsView.refresh();

    if (model === 'codex') notifications.notifyCodexHooksTrust();

    await openChatPanel(opts, workspaceId);
  });

  // IDE 재시작 시 직전 챗 탭들을 복구 — webview state(sessionId/model/workspaceId)로
  // SpawnOptions 재구성 후 ChatPanel.revive로 기존 panel을 wrap한다. PTY는 새로 spawn되며
  // claude/codex/agy 어댑터가 sessionId 기반 --resume을 알아서 처리.
  const serializer: vscode.WebviewPanelSerializer = {
    async deserializeWebviewPanel(panel: vscode.WebviewPanel, state: unknown): Promise<void> {
      const s = state as { sessionId?: string; model?: CliKind; workspaceId?: string; modelSessionId?: string } | null;
      if (!s || !s.sessionId || !s.model || !s.workspaceId) {
        panel.dispose();
        return;
      }
      const folder = vscode.workspace.workspaceFolders?.[0]?.uri;
      if (!folder) {
        panel.dispose();
        return;
      }
      const availability = checkAvailability(s.model);
      if (!availability.found) {
        notifications.notifyCliNotFound(availability.name);
        panel.dispose();
        return;
      }
      // modelSessionId(codex thread_id / agy UUID)는 PTY spawn 직후 비동기로 캡처되어 레지스트리에만
      // 영속되고, webview state에는 생성 시점 값(codex/agy는 보통 null)이 박힌 채 갱신되지 않는다.
      // 그래서 복원 때 state의 modelSessionId를 그대로 믿으면 resume 인자가 비어 새 세션으로 fallback된다
      // (openSession이 정상인 이유는 레지스트리를 읽기 때문). 복원도 레지스트리를 SSOT로 삼아 최신 값을 읽는다.
      await workspaceReady;
      const sessions = await getSessions(s.workspaceId);
      const meta = sessions.find((m) => m.sessionId === s.sessionId);
      const restored = meta
        ? await reclaimPendingModelSessionId(meta)
        : undefined;
      const opts = await buildReopenOptions({
        model: s.model,
        workspaceId: s.workspaceId,
        sessionId: s.sessionId,
        defaultCwd: folder.fsPath,
        modelSessionId: restored ?? s.modelSessionId,
        meta,
      });
      // activate의 resetAllSessionsActive(모든 세션 비활성)와 경합 회피 — reset 완료 후 active 표시.
      // 안 기다리면 reset이 이 복구된 세션의 active 플래그를 덮어써 비활성으로 남을 수 있음 (V-21).
      if (pendingResetDone) await pendingResetDone;
      await markSessionActive(s.workspaceId, s.sessionId);
      void sessionsView.refresh();
      const chat = ChatPanel.revive(panel, assets, opts);
      chat.onDispose(async () => {
        await markSessionClosed(s.workspaceId!, s.sessionId!);
        void sessionsView.refresh();
      });
    },
  };
  context.subscriptions.push(vscode.window.registerWebviewPanelSerializer('agentbridge.chat', serializer));

  // HTML 뷰어 (0.7.0). 커스텀 에디터라 탭이 곧 에디터다 — 탭을 닫으면 그 뷰어의 서버가 함께
  // 내려간다. 프로바이더 자신도 subscriptions에 넣는다: 창을 통째로 닫을 때 남은 서버를 내리는
  // 자리가 거기 하나뿐이다.
  const htmlViewer = new HtmlViewerProvider(context.extensionUri);
  const openHtmlViewer = vscode.commands.registerCommand('agentbridge.openHtmlViewer', async () => {
    const uri = vscode.window.activeTextEditor?.document.uri;
    if (!uri) return;
    // 원격은 범위 밖이다 — 웹뷰와 서버가 다른 기계에서 돌아 127.0.0.1이 서로 다른 곳을 가리킨다.
    if (vscode.env.remoteName) {
      void vscode.window.showWarningMessage(
        vscode.l10n.t('AgentBridge: the HTML viewer runs on local workspaces only.'),
      );
      return;
    }
    await vscode.commands.executeCommand('vscode.openWith', uri, HtmlViewerProvider.viewType);
    await closeTabsFor(uri, 'text');
  });
  const closeHtmlViewer = vscode.commands.registerCommand('agentbridge.closeHtmlViewer', async () => {
    // activeCustomEditorId는 어느 뷰 타입인지만 알려준다. 무엇을 열고 있는지는 뷰어가 안다.
    const target = htmlViewer.activeTarget();
    if (!target) return;
    await vscode.commands.executeCommand('vscode.openWith', target.page, 'default');
    await closeTabsFor(target.uri, 'viewer');
  });
  context.subscriptions.push(
    vscode.window.registerCustomEditorProvider(HtmlViewerProvider.viewType, htmlViewer, {
      webviewOptions: { retainContextWhenHidden: true },
      supportsMultipleEditorsPerDocument: false,
    }),
    htmlViewer,
    openHtmlViewer,
    closeHtmlViewer,
  );

  context.subscriptions.push(
    newSession, newSessionFromTab, newSessionWithModel, openSessionCmd, selectSessionCmd, refineCmd, resetCmd, renameCmd, deleteCmd,
    output.getOutputChannel(),
  );
}

// 탭 전환의 뒷정리. `vscode.openWith`는 같은 파일의 다른 편집기를 새 탭으로 연다 — 원래 탭을
// 바꾸지 않는다(실측). 그래서 연 뒤에 반대편 탭을 닫아야 "버튼 하나가 두 방향을 맡는다"가 된다.
async function closeTabsFor(uri: vscode.Uri, kind: 'text' | 'viewer'): Promise<void> {
  const key = uri.toString();
  const targets = vscode.window.tabGroups.all
    .flatMap((group) => group.tabs)
    .filter((tab) => {
      const input = tab.input;
      if (kind === 'text') {
        return input instanceof vscode.TabInputText && input.uri.toString() === key;
      }
      return (
        input instanceof vscode.TabInputCustom &&
        input.viewType === HtmlViewerProvider.viewType &&
        input.uri.toString() === key
      );
    });
  if (targets.length > 0) await vscode.window.tabGroups.close(targets, true);
}

function timeAgo(iso: string): string {
  const diff = Date.now() - new Date(iso).getTime();
  const mins = Math.floor(diff / 60_000);
  if (mins < 1) return 'just now';
  if (mins < 60) return `${mins}m ago`;
  const hours = Math.floor(mins / 60);
  if (hours < 24) return `${hours}h ago`;
  return `${Math.floor(hours / 24)}d ago`;
}

export async function deactivate(): Promise<void> {
  if (windowMarkerDir) removeWindowMarker(windowMarkerDir);
  // 진행 중 turn flush를 await한 뒤 종료 — 모델 응답 직후 종료 시 마지막 턴 유실 방지 (V-07).
  // 내려가는 중임을 알린다 — 이때 닫히는 탭에는 닫기 확인을 띄우지 않는다 (0.5.0 W8).
  markShuttingDown();
  // VS Code는 deactivate가 반환한 Promise를 (타임아웃 한도 내에서) 기다린다.
  await Promise.allSettled(getAllPanels().map((p) => p.disposeAndFlush()));
}

// CLI 어댑터 — claude/codex/agy 각 CLI의 spawn 옵션을 빌드한다.
// hook 설치 + envProbe + hookStatusStore 인스턴스를 의존성으로 받는 팩토리.

import { randomUUID } from 'crypto';
import { promises as fs } from 'fs';
import { join } from 'path';
import { homedir } from 'os';
import type { SpawnOptions } from '../pty/types';
import type { EnvProbe, ProbeResult } from '../envProbe';
import type { HookInstaller } from '../hookInstaller';
import type { SkillInstaller } from '../skillInstaller';
import type { CliKind } from '../shared/cli';
import type { HookStatusStore } from '../hookStatusStore';
import type { Logger } from '../interfaces';
import { noopLogger } from '../interfaces';
import { resolveResumeArgs } from './agyResume';
import { resolveHookCaptureFile } from './hookSessionCapture';
import { resolveTurnSignalFile } from './turnSignal';
import { parseWritableRoots, buildWritableRootsArgs } from './codexSandbox';
import { filterLaunchArgs } from './launchArgs';
import { buildAgentBridgeInstructions } from '../memoryInstructions';
import { syncProfileIndex } from '../globalStore';
import { getGlobalDir } from '../globalPaths';
import { MEMORY_SCOPES } from '../shared/global';
import { resolveProfileIdForScope } from '../agentCli/read';
import { isSubSessionCaller } from '../agentCli/write';
import { renderRunPrefix } from '../skillTemplate';

// agy 언어 서버의 CSRF 토큰을 정하는 기동 환경 변수 (research/04).
export const AGY_CSRF_TOKEN_ENV = 'ANTIGRAVITY_SERVER_CSRF_TOKEN';

export type CliAdapterOptions = {
  envProbe: EnvProbe;
  // 옵셔널 — 미제공 시 buildSpawnOptions가 hook 설치 단계 skip. 데스크탑처럼 자체 hook 시스템을
  // 가진 호스트는 hookInstaller 안 주입하고 spawn 후 별도로 hooks 설치 가능.
  hookInstaller?: HookInstaller;
  // 옵셔널 — 미제공 시 스킬 설치 단계를 건너뛴다. 훅과 같은 자리에서 같은 시점에 돈다(B-5).
  skillInstaller?: SkillInstaller;
  hookStatusStore?: HookStatusStore;
  // <storageRoot>/workspaces/<workspaceId> — 그 워크스페이스의 데이터 폴더.
  // 훅이 신원으로 쓰는 AGENTBRIDGE_WS_DIR이자 캡처 파일이 떨어지는 자리다.
  workspaceDir: (workspaceId: string) => string;
  // 저장소 루트. codex 샌드박스에 쓰기 허용으로 더할 폴더다(B-5). 없으면 그 인자를 붙이지 않는다.
  storageRoot?: string;
  // 테스트만 오버라이드 — codex 설정을 읽을 홈.
  homeDir?: string;
  logger?: Logger;
  // 이 창이 깐 에이전트용 CLI 경로. PTY에 AGENTBRIDGE_CLI로 넘겨 훅 안내가 이 경로를 쓰게 한다
  // (0.10.0 — 개발 창은 dev-bin, 설치본 창은 공용 bin). 없으면 넘기지 않는다.
  cliPath?: string;
  // 띄울 때마다 부르는 사용자 실행 인자(0.10.0 spec/01). 없으면 빈 목록.
  launchArgs?: (kind: CliKind) => readonly string[];
  // 금지 인자가 빠져서 나갔을 때만 부른다.
  onLaunchArgsDropped?: (kind: CliKind, dropped: string[]) => void;
};

// 서브에이전트를 띄울 때 함께 넘기는 값 (0.5.0 B-6·B-8).
//
// 첫 프롬프트는 기동 인자로 들어간다. 셋 다 인자로 받고 그대로 대화형에 남는 것을 실측으로
// 확인했다(research 10 §1). 띄운 뒤 화면에 타이핑해 넣는 경로를 두지 않는 이유는 그쪽이
// 하니스마다 다르고 조용히 실패하기 때문이다.
//
// resume에는 첫 프롬프트를 다시 넣지 않는다. 이어서 여는 세션은 이미 그 말을 들었다.
export type SpawnExtras = {
  initialPrompt?: string;
  // 이 세션이 서브라면 부모의 세션 id. 기록의 뿌리를 세션 폴더로 가르는 것은 호스트 몫이고
  // 여기서는 SpawnOptions에 실어 나르기만 한다.
  parentSessionId?: string;
  // 넘긴 세션 id가 '이어서 여는 것'이 아니라 '방금 발급한 것'임을 알린다. 서브 스폰은 레코드를
  // 먼저 쓰기 위해 id를 밖에서 발급하는데(B-7), 그 값을 resume 자리로 받으면 어댑터가 이어서
  // 여는 세션으로 보고 첫 프롬프트를 빼 버린다.
  freshSession?: boolean;
  // 서브에이전트에 지정된 모델 이름과 effort (0.8.0). 주지 않으면 각 하니스가 자기 설정을 쓴다.
  subModel?: string;
  subEffort?: string;
  // 서브를 띄우는 메인이 정한 이름 (0.11.0 spec/03 §4). claude는 기동 인자로 받고, codex·agy는
  // 호스트가 하니스 세션이 생긴 뒤 넣는다.
  title?: string;
};

// 모델·effort 지정이 있을 때만 하니스별 인자로 바꾼다 (0.8.0). 프롬프트나 이어 열기 인자와
// 섞이지 않는 자리에 들어가도록 별도 조각으로 낸다.
function buildModelArgs(kind: CliKind, extras?: SpawnExtras): string[] {
  const model = extras?.subModel;
  if (!model) return [];
  const effort = extras?.subEffort;
  switch (kind) {
    case 'claude':
      return effort ? ['--model', model, '--effort', effort] : ['--model', model];
    case 'codex':
      return effort ? ['-m', model, '-c', `model_reasoning_effort="${effort}"`] : ['-m', model];
    case 'agy':
      return ['--model', effort ? `${model}-${effort}` : model];
  }
}

export interface CliAdapterSet {
  claude: {
    isAvailable(): ProbeResult;
    buildSpawnOptions(
      cwd: string,
      workspaceId: string,
      resumeSessionId?: string,
      extras?: SpawnExtras,
    ): Promise<SpawnOptions>;
  };
  codex: {
    isAvailable(): ProbeResult;
    buildSpawnOptions(
      cwd: string,
      workspaceId: string,
      resumeSessionId?: string,
      resumeModelSessionId?: string,
      extras?: SpawnExtras,
    ): Promise<SpawnOptions>;
  };
  agy: {
    isAvailable(): ProbeResult;
    buildSpawnOptions(
      cwd: string,
      workspaceId: string,
      resumeSessionId?: string,
      resumeModelSessionId?: string,
      extras?: SpawnExtras,
    ): Promise<SpawnOptions>;
  };
}

export function createCliAdapters(opts: CliAdapterOptions): CliAdapterSet {
  const log = opts.logger ?? noopLogger;
  const { envProbe, hookInstaller, skillInstaller, hookStatusStore, workspaceDir } = opts;
  const home = opts.homeDir ?? homedir();

  // codex 설정의 쓰기 허용 폴더. 못 읽으면 빈 목록으로 본다 — 그 경우 우리 폴더만 열린다.
  async function readCodexWritableRoots(): Promise<string[]> {
    try {
      return parseWritableRoots(await fs.readFile(join(home, '.codex', 'config.toml'), 'utf8'));
    } catch {
      return [];
    }
  }

  // 스킬은 발견 가능성을 높이는 수단이지 전제가 아니다(B-5). 실패해도 명령은 그대로 돌므로
  // 훅과 달리 세션 상태를 내리지 않고 로그만 남긴다.
  async function installSkill(agent: CliKind): Promise<void> {
    if (!skillInstaller) return;
    try {
      await skillInstaller.install(agent);
    } catch (err) {
      log.warn(`skillInstaller: ${agent} 스킬 설치 실패 — ${err instanceof Error ? err.message : String(err)}`);
    }
  }

  function userArgs(kind: CliKind): string[] {
    const raw = opts.launchArgs?.(kind) ?? [];
    const { kept, dropped } = filterLaunchArgs(kind, raw);
    if (dropped.length > 0) {
      log.log(`launchArgs: ${kind} 뺌 — ${dropped.join(' ')}`);
      opts.onLaunchArgsDropped?.(kind, dropped);
    }
    return kept;
  }

  async function claudeSessionFileExists(uuid: string): Promise<boolean> {
    const root = join(home, '.claude', 'projects');
    let projects: string[];
    try {
      projects = await fs.readdir(root);
    } catch {
      return false;
    }
    for (const p of projects) {
      try {
        await fs.access(join(root, p, `${uuid}.jsonl`));
        return true;
      } catch {
        /* next */
      }
    }
    return false;
  }

  // AgentBridge 지시문 (0.11.0 spec/02 §3). 목차를 맞춘 뒤 지시문을 만들어 하니스별 인자로 낸다.
  // 저장소 루트나 CLI 경로를 모르면(테스트·데스크탑 호스트) 붙이지 않는다. 실패해도 세션은 뜬다.
  async function instructionArgs(
    kind: CliKind,
    wsDir: string,
    sessionId: string,
    parentSessionId: string | undefined,
  ): Promise<string[]> {
    if (!opts.storageRoot || !opts.cliPath) return [];
    try {
      // 이어 열 때는 부모 id가 안 넘어올 수 있어 세션 기록으로도 본다.
      const isSub = !!parentSessionId || (await isSubSessionCaller(wsDir, sessionId));
      const globalDir = getGlobalDir(opts.storageRoot);
      // 목차는 경로만 준다. 띄우기 전에 다시 만들어 모델이 읽을 파일이 최신이게 한다.
      const paths: Record<string, string | null> = { global: null, project: null };
      for (const scope of MEMORY_SCOPES) {
        const profileId = await resolveProfileIdForScope(wsDir, scope);
        if (!profileId) continue;
        paths[scope] = await syncProfileIndex(globalDir, profileId, scope).catch(() => null);
      }
      const text = buildAgentBridgeInstructions({
        isSub,
        run: renderRunPrefix({ execPath: process.execPath, cliPath: opts.cliPath }),
        globalIndexPath: paths.global,
        projectIndexPath: paths.project,
      });
      const sessionDir = join(wsDir, 'sessions', sessionId);
      if (kind === 'codex') return ['-c', `developer_instructions=${JSON.stringify(text)}`];
      if (kind === 'claude') {
        await fs.mkdir(sessionDir, { recursive: true });
        const file = join(sessionDir, 'agentbridge-instructions.md');
        await fs.writeFile(file, text, 'utf8');
        return ['--append-system-prompt-file', file];
      }
      // agy: 이 폴더를 작업 영역에 붙이면 그 GEMINI.md를 매 턴 규칙으로 읽는다(research/02 §3.4·§3.6).
      const agyDir = join(sessionDir, 'agy');
      await fs.mkdir(agyDir, { recursive: true });
      await fs.writeFile(join(agyDir, 'GEMINI.md'), text, 'utf8');
      return ['--add-dir', agyDir];
    } catch (err) {
      log.warn(`${kind}Adapter: AgentBridge 지시문을 붙이지 못했다 — ${err instanceof Error ? err.message : String(err)}`);
      return [];
    }
  }

  return {
    claude: {
      isAvailable: () => envProbe.probe('claude'),

      async buildSpawnOptions(cwd, workspaceId, resumeSessionId, extras) {
        const sessionId = resumeSessionId ?? randomUUID();
        // 방금 발급한 id면 이어서 여는 것이 아니다.
        const resuming = !!resumeSessionId && !extras?.freshSession;
        const wsDir = workspaceDir(workspaceId);
        const env = {
          ...envProbe.getShellEnv(),
          AGENTBRIDGE_WS_SESSION: sessionId,
          AGENTBRIDGE_WS_DIR: wsDir,
          ...(opts.cliPath ? { AGENTBRIDGE_CLI: opts.cliPath } : {}),
        };
        const probe = envProbe.probe('claude');
        const command = probe.resolvedPath ?? 'claude';

        if (hookInstaller) {
          try {
            await hookInstaller.installClaudeHooks();
            await hookInstaller.cleanupLegacyHooks(cwd);
            await installSkill('claude');
            hookStatusStore?.clearDisabled(workspaceId, 'claude');
          } catch (err) {
            const msg = err instanceof Error ? err.message : String(err);
            log.warn(`claudeAdapter: hook install failed — ${msg}`);
            hookStatusStore?.setDisabled(workspaceId, 'claude', msg);
          }
        }

        // 우리 워크스페이스 폴더는 작업 폴더 밖이라 claude가 읽기 전에 승인을 요구한다.
        // 세션 인자라 우리가 띄운 세션에만 걸린다.
        //
        // 첨부 폴더(저장소 루트의 attachments/)는 열지 않는다. 프로젝트 공용이라 열면 이 세션이
        // 다른 프로젝트의 첨부까지 읽게 된다. 첨부는 대화형 승인 한 번으로 읽힌다.
        //
        // 우리 CLI 하나만 승인 없이 열어준다(B-5). 호출마다 승인 창이 뜨면 맥락을 모델의
        // 자발적 호출에 건 것이 성립하지 않는다. 여는 것은 이 명령 하나이고 세션에만 걸린다.
        // 승인 개방은 기동 인자가 아니라 전역 설정의 permissions.allow에 있다(hookInstaller).
        // `--allowedTools`는 값을 공백으로 쪼개므로 우리 규칙처럼 공백이 든 것은 통째로 버려진다.
        const accessArgs = ['--add-dir', wsDir];
        const sessionArgs = !resuming
          ? ['--session-id', sessionId]
          : (await claudeSessionFileExists(sessionId))
            ? ['--resume', sessionId]
            : (log.log(
                `claudeAdapter: resume 불가 (jsonl 없음) — 새 세션으로 fallback (sessionId=${sessionId.slice(0, 8)})`,
              ),
              ['--session-id', sessionId]);
        // 첫 프롬프트 앞에는 `--`가 필요하다. `--add-dir`와 `--allowedTools`가 값을 여러 개 받는
        // 옵션이라, 구분자 없이 뒤에 붙이면 프롬프트가 그 옵션의 값으로 먹힌다(라이브에서 확인:
        // "Input must be provided ... when using --print"). resume에는 붙이지 않는다 — 이어서
        // 여는 세션은 이미 그 말을 들었다.
        const prefixArgs = userArgs('claude');
        const modelArgs = buildModelArgs('claude', extras);
        const promptArgs = !resuming && extras?.initialPrompt ? ['--', extras.initialPrompt] : [];
        // 이어 열 때는 넣지 않는다 — 그 뒤 하니스나 사용자가 바꾼 이름을 되돌리게 된다.
        const nameArgs = !resuming && extras?.title ? ['--name', extras.title] : [];
        const memArgs = await instructionArgs('claude', wsDir, sessionId, extras?.parentSessionId);
        const args = [
          ...prefixArgs,
          ...sessionArgs,
          ...accessArgs,
          ...memArgs,
          ...modelArgs,
          ...nameArgs,
          ...promptArgs,
        ];

        return {
          command,
          args,
          cwd,
          env,
          terminalName: 'Claude',
          model: 'claude',
          workspaceId,
          sessionId,
          parentSessionId: extras?.parentSessionId,
          turnSignalFilePath: resolveTurnSignalFile(wsDir, sessionId),
        };
      },
    },

    codex: {
      isAvailable: () => envProbe.probe('codex'),

      async buildSpawnOptions(cwd, workspaceId, resumeSessionId, resumeModelSessionId, extras) {
        const sessionId = resumeSessionId ?? randomUUID();
        const resuming = !!resumeSessionId && !extras?.freshSession;
        const wsDir = workspaceDir(workspaceId);
        const env = {
          ...envProbe.getShellEnv(),
          AGENTBRIDGE_WS_SESSION: sessionId,
          AGENTBRIDGE_WS_DIR: wsDir,
          ...(opts.cliPath ? { AGENTBRIDGE_CLI: opts.cliPath } : {}),
        };
        const hookCaptureFilePath = resolveHookCaptureFile(wsDir, sessionId);
        const turnSignalFilePath = resolveTurnSignalFile(wsDir, sessionId);
        const probe = envProbe.probe('codex');
        const command = probe.resolvedPath ?? 'codex';

        if (hookInstaller) {
          try {
            await hookInstaller.installCodexHooks();
            await hookInstaller.cleanupLegacyHooks(cwd);
            await installSkill('codex');
            hookStatusStore?.clearDisabled(workspaceId, 'codex');
          } catch (err) {
            const msg = err instanceof Error ? err.message : String(err);
            log.warn(`codexAdapter: hook install failed — ${msg}`);
            hookStatusStore?.setDisabled(workspaceId, 'codex', msg);
          }
        }

        // 우리 저장소 한 폴더만 쓰기 허용으로 더한다. 샌드박스 모드는 건드리지 않는다 —
        // 사용자가 read-only로 두었으면 그 결정이 유지된다.
        const sandboxArgs = opts.storageRoot
          ? buildWritableRootsArgs(opts.storageRoot, await readCodexWritableRoots())
          : [];

        const prefixArgs = userArgs('codex');
        const modelArgs = [
          ...(await instructionArgs('codex', wsDir, sessionId, extras?.parentSessionId)),
          ...buildModelArgs('codex', extras),
        ];
        let args: string[];
        let modelSessionId: string | undefined = resumeModelSessionId;

        // 첫 프롬프트는 위치 인자다. 새 세션일 때만 붙는다.
        const promptArgs = !resuming && extras?.initialPrompt ? [extras.initialPrompt] : [];

        if (!resuming) {
          args = [...prefixArgs, ...sandboxArgs, ...modelArgs, ...promptArgs];
        } else if (resumeModelSessionId) {
          args = [...prefixArgs, ...sandboxArgs, ...modelArgs, 'resume', resumeModelSessionId];
        } else {
          log.warn(
            `codexAdapter: resume 요청이지만 thread_id 없음 — 새 세션으로 fallback (sessionId=${sessionId.slice(0, 8)})`,
          );
          args = [...prefixArgs, ...sandboxArgs, ...modelArgs];
          modelSessionId = undefined;
        }

        return {
          command,
          args,
          cwd,
          env,
          terminalName: 'Codex',
          model: 'codex',
          workspaceId,
          sessionId,
          modelSessionId,
          parentSessionId: extras?.parentSessionId,
          hookCaptureFilePath,
          turnSignalFilePath,
        };
      },
    },

    agy: {
      isAvailable: () => envProbe.probe('agy'),

      async buildSpawnOptions(cwd, workspaceId, resumeSessionId, resumeModelSessionId, extras) {
        const sessionId = resumeSessionId ?? randomUUID();
        const resuming = !!resumeSessionId && !extras?.freshSession;
        const wsDir = workspaceDir(workspaceId);
        const env = {
          ...envProbe.getShellEnv(),
          AGENTBRIDGE_WS_SESSION: sessionId,
          AGENTBRIDGE_WS_DIR: wsDir,
          ...(opts.cliPath ? { AGENTBRIDGE_CLI: opts.cliPath } : {}),
          // 켜진 agy의 언어 서버에 이름 바꾸기를 보낼 때 쓰는 토큰. agy는 이 값을 CSRF 토큰으로
          // 쓴다. 호스트는 PTY의 기동 환경에서 다시 읽는다 (0.11.0 spec/03 §5).
          [AGY_CSRF_TOKEN_ENV]: randomUUID(),
        };
        const hookCaptureFilePath = resolveHookCaptureFile(wsDir, sessionId);
        const turnSignalFilePath = resolveTurnSignalFile(wsDir, sessionId);
        const probe = envProbe.probe('agy');
        const command = probe.resolvedPath ?? 'agy';

        if (hookInstaller) {
          try {
            await hookInstaller.installAgyHooks();
            await hookInstaller.cleanupLegacyHooks(cwd);
            await installSkill('agy');
            hookStatusStore?.clearDisabled(workspaceId, 'agy');
          } catch (err) {
            const msg = err instanceof Error ? err.message : String(err);
            log.warn(`agyAdapter: hook install failed — ${msg}`);
            hookStatusStore?.setDisabled(workspaceId, 'agy', msg);
          }
        }

        const userPrefix = userArgs('agy');
        const cwdArgs = [
          ...(cwd ? ['--add-dir', cwd] : []),
          ...(await instructionArgs('agy', wsDir, sessionId, extras?.parentSessionId)),
        ];
        const modelArgs = buildModelArgs('agy', extras);
        // agy의 첫 프롬프트는 위치 인자가 아니라 -i다. --print와 달리 답한 뒤에도 대화형으로 남는다.
        const promptArgs = !resuming && extras?.initialPrompt ? ['-i', extras.initialPrompt] : [];
        // --remote-control을 켠 채 -i로 띄우면 agy가 첫 턴을 실행은 하되 화면에 그리지 않는다
        // (agy 1.5.14 실측). 그때는 원격 컨트롤을 빼고 띄워 호스트가 첫 턴 시작 뒤 입력으로 켠다.
        const lateRemoteControl = promptArgs.length > 0 && userPrefix.includes('--remote-control');
        const prefixArgs = lateRemoteControl ? userPrefix.filter((a) => a !== '--remote-control') : userPrefix;

        let args: string[];
        let modelSessionId: string | undefined = resumeModelSessionId;

        if (!resuming) {
          args = [...prefixArgs, ...cwdArgs, ...modelArgs, '--dangerously-skip-permissions', ...promptArgs];
        } else if (resumeModelSessionId) {
          try {
            const resumeArgs = await resolveResumeArgs({
              sessionId: resumeModelSessionId,
              logger: log,
            });
            args = [...prefixArgs, ...cwdArgs, ...modelArgs, ...resumeArgs, '--dangerously-skip-permissions'];
          } catch (err) {
            log.warn(`agyAdapter: resume 불가 — 새 세션으로 fallback (${String(err)})`);
            args = [...prefixArgs, ...cwdArgs, ...modelArgs, '--dangerously-skip-permissions'];
            modelSessionId = undefined;
          }
        } else {
          log.warn(
            `agyAdapter: resume 요청이지만 conversation UUID 없음 — 새 세션으로 fallback (sessionId=${sessionId.slice(0, 8)})`,
          );
          args = [...prefixArgs, ...cwdArgs, ...modelArgs, '--dangerously-skip-permissions'];
        }

        return {
          command,
          args,
          cwd,
          env,
          terminalName: 'Antigravity',
          model: 'agy',
          workspaceId,
          sessionId,
          modelSessionId,
          parentSessionId: extras?.parentSessionId,
          hookCaptureFilePath,
          turnSignalFilePath,
          ...(lateRemoteControl ? { commandAfterTurnStart: '/remote-control' } : {}),
        };
      },
    },
  };
}

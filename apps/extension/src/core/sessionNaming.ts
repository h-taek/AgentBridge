// 세션 이름 흐름 (0.11.0 spec/03 §2·§3).
//
// 표시 이름은 workspace.json의 title이다. AgentBridge에서 바꾼 이름은 먼저 title과 '하니스에 넣지
// 않은 이름'(pendingHarnessTitle)에 적고 하니스에 넣는다. 넣을 곳(하니스 세션)이 아직 없으면
// 남겨 두고, 생기면 넣는다. 넣기 전에는 하니스 이름을 읽어 덮지 않는다. 턴 기록이 끝날 때는
// 하니스 이름을 읽어 title을 맞춘다.

import {
  AGY_CSRF_TOKEN_ENV,
  appendClaudeCustomTitle,
  findClaudeTranscript,
  readAgyConversationTitle,
  readClaudeSessionName,
  readCodexThreadName,
  renameClaudeViaSocket,
  setCodexThreadName,
  updateAgyTitleViaServer,
  writeAgyTitleFile,
  type EnvProbe,
  type SessionMeta,
  type SessionUpdatePatch,
} from '@agentbridge/core';

// 그 세션 탭에서 살아 있는 하니스 프로세스. PTY는 `exec`로 하니스가 되므로 PID가 하니스의 것이다.
export interface HarnessProcess {
  pid: number;
  env: Record<string, string>;
}

// 하니스와 주고받는 두 일. 'no-target'은 넣을 곳이 아직 없다는 뜻이고 실패가 아니다.
export interface HarnessNameOps {
  read(session: SessionMeta): Promise<string | null>;
  write(session: SessionMeta, live: HarnessProcess | undefined, name: string): Promise<'done' | 'no-target'>;
}

export interface SessionNamingDeps {
  store: {
    loadSession(workspaceId: string, sessionId: string): Promise<SessionMeta>;
    updateSessionMeta(workspaceId: string, sessionId: string, patch: SessionUpdatePatch): Promise<void>;
  };
  ops: HarnessNameOps;
  liveProcess(sessionId: string): HarnessProcess | undefined;
  // title이 바뀌었을 때 — 탭 제목과 목록을 고친다. undefined면 하니스 표시명으로 돌아간 것이다.
  onTitleChanged(session: SessionMeta, title: string | undefined): void;
  warn(message: string): void;
}

let deps: SessionNamingDeps | undefined;

export function initSessionNaming(d: SessionNamingDeps): void {
  deps = d;
}

function need(): SessionNamingDeps {
  if (!deps) throw new Error('sessionNaming: initSessionNaming 전에 불렸다');
  return deps;
}

// 같은 세션의 일은 차례로 한다 — 턴 기록 뒤 읽기와 이름 넣기가 겹치면 넣기 전의 이름으로 덮인다.
const queues = new Map<string, Promise<void>>();

function serial(sessionId: string, fn: () => Promise<void>): Promise<void> {
  const prev = queues.get(sessionId) ?? Promise.resolve();
  const next = prev.then(fn, fn);
  const tail = next.catch(() => {});
  queues.set(sessionId, tail);
  void tail.then(() => {
    if (queues.get(sessionId) === tail) queues.delete(sessionId);
  });
  return next;
}

// AgentBridge에서 이름을 바꿀 때. push가 거짓이면 적기만 한다 — 그 세션을 쥔 다른 창이 넣는다.
export async function renameSession(
  workspaceId: string,
  sessionId: string,
  name: string,
  opts: { push?: boolean } = {},
): Promise<void> {
  const d = need();
  await serial(sessionId, () =>
    d.store.updateSessionMeta(workspaceId, sessionId, { title: name, pendingHarnessTitle: name }),
  );
  if (opts.push !== false) await flushPendingTitle(workspaceId, sessionId);
}

export function flushPendingTitle(workspaceId: string, sessionId: string): Promise<void> {
  return serial(sessionId, () => flushLocked(workspaceId, sessionId));
}

// 턴 기록이 끝날 때. 넣지 않은 이름이 있으면 먼저 넣는다.
export function syncTitleFromHarness(workspaceId: string, sessionId: string): Promise<void> {
  return serial(sessionId, async () => {
    const s = await need().store.loadSession(workspaceId, sessionId);
    if (s.pendingHarnessTitle) return flushLocked(workspaceId, sessionId);
    await applyHarnessName(workspaceId, s);
  });
}

async function flushLocked(workspaceId: string, sessionId: string): Promise<void> {
  const d = need();
  const s = await d.store.loadSession(workspaceId, sessionId);
  const name = s.pendingHarnessTitle;
  if (!name) return;
  let result: 'done' | 'no-target';
  try {
    result = await d.ops.write(s, d.liveProcess(sessionId), name);
  } catch (err) {
    // 넣지 못했다 — 알리고 하니스 이름으로 되돌린다. 하니스 이름이 없으면 표시명으로 돌아간다.
    d.warn(err instanceof Error ? err.message : String(err));
    const harness = await d.ops.read(s).catch(() => null);
    await d.store.updateSessionMeta(workspaceId, sessionId, {
      pendingHarnessTitle: undefined,
      title: harness ?? undefined,
    });
    if ((harness ?? undefined) !== s.title) d.onTitleChanged(s, harness ?? undefined);
    return;
  }
  if (result === 'no-target') return;
  // 넣었으니 하니스 이름은 이 이름이다. 다시 읽어 맞추는 것은 다음 턴 기록 때 한다 — 하니스가
  // 기록에 늦게 쓰면 지금 읽은 옛 이름으로 덮인다.
  await d.store.updateSessionMeta(workspaceId, sessionId, { pendingHarnessTitle: undefined });
}

async function applyHarnessName(workspaceId: string, s: SessionMeta): Promise<void> {
  const d = need();
  const name = await d.ops.read(s).catch(() => null);
  if (!name || name === s.title) return;
  await d.store.updateSessionMeta(workspaceId, s.sessionId, { title: name });
  d.onTitleChanged(s, name);
}

// ─── 실제 하니스 ────────────────────────────────────────────────────────

export function createHarnessNameOps(envProbe: EnvProbe): HarnessNameOps {
  return {
    async read(s) {
      switch (s.model) {
        case 'claude':
          return readClaudeSessionName(s.sessionId);
        case 'codex':
          return s.modelSessionId ? readCodexThreadName(s.modelSessionId) : null;
        case 'agy':
          return s.modelSessionId ? readAgyConversationTitle(s.modelSessionId) : null;
      }
    },

    async write(s, live, name) {
      switch (s.model) {
        case 'claude': {
          // claude는 우리 세션 id가 곧 하니스 세션 id다. 켜져 있으면 소켓, 없으면 기록 파일.
          if (live && (await renameClaudeViaSocket(s.sessionId, name)) === 'sent') {
            await waitForClaudeName(s.sessionId, name);
            return 'done';
          }
          return (await appendClaudeCustomTitle(s.sessionId, name)) ? 'done' : 'no-target';
        }
        case 'codex': {
          if (!s.modelSessionId) return 'no-target';
          const probe = envProbe.probe('codex');
          await setCodexThreadName({
            command: probe.resolvedPath ?? 'codex',
            env: { ...process.env, ...envProbe.getShellEnv() },
            threadId: s.modelSessionId,
            name,
          });
          return 'done';
        }
        case 'agy': {
          if (!s.modelSessionId) return 'no-target';
          const token = live?.env[AGY_CSRF_TOKEN_ENV];
          if (live && token) {
            await updateAgyTitleViaServer({ pid: live.pid, token, conversationId: s.modelSessionId, name });
          } else {
            await writeAgyTitleFile(s.modelSessionId, name);
          }
          return 'done';
        }
      }
    },
  };
}

// 소켓은 응답이 없고 claude가 기록에 쓰는 것은 조금 뒤다. 바로 읽으면 옛 이름을 읽어 덮으므로
// 기록에 새 이름이 보일 때까지 기다린다. 끝내 안 보이면 넘어간다 — 표시 이름은 이미 새 이름이다.
async function waitForClaudeName(sessionId: string, name: string, timeoutMs = 3_000): Promise<void> {
  const end = Date.now() + timeoutMs;
  while (Date.now() < end) {
    if (!(await findClaudeTranscript(sessionId))) return;
    if ((await readClaudeSessionName(sessionId)) === name) return;
    await new Promise((r) => setTimeout(r, 200));
  }
}

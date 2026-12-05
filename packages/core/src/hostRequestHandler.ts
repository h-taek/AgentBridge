// 호스트 쪽 요청 처리기 (0.5.0 3단계 W6; 0.10.0에서 큐로 바뀜).
//
// 저장소를 감시하다 요청 파일(<id>.req.json)이 생기면, **우리가 소유한 세션의 것만** 집어 처리한다.
// 세션 소유 기록(owner.json)이 이미 있으므로 선점 규칙을 새로 만들지 않는다.
//
// 큐다. 세션 하나에 요청이 여러 개 쌓일 수 있다(그 세션의 CLI 명령과 열린 창 덱이 둘 다 보낸다).
// 한 세션의 요청은 `at` 순서로, 한 번에 하나씩 처리한다. 집기는 rename이라 겹쳐 불려도 같은
// 요청을 두 번 처리하지 않는다. 이름이 안전한 id 규칙에 안 맞는 파일은 무시한다.
// 보내는 쪽이 이미 포기한 요청(at이 종류별 시한보다 오래됨)은 실행하지 않고 버린다.
// 처리가 끝나면 답장(<id>.res.json)을 쓰고 집은 파일을 지운다. 가져가는 사람이 없어진 오래된
// 답장·집은 파일·안 집힌 요청은 드레인할 때 함께 청소한다(HOST_REQUEST_SWEEP_AGE_MS).
//
// 이 단계의 종류는 왕복 확인 하나다. PTY를 만지는 넷은 4단계에서 여기에 종류로 붙는다.

import { promises as fsp } from 'fs';
import { join } from 'path';
import { createSessionFileWatcher, type SessionFileWatcher } from './sessionFileWatcher';
import { readOwner } from './sessionOwner';
import {
  HOST_REQ_SUFFIX,
  claimHostRequest,
  completeHostRequest,
  discardHostRequest,
  hostRequestsDir,
  isHostRequestExpired,
  isSafeHostRequestId,
  sweepHostRequestFiles,
  type HostRequest,
  type HostResult,
} from './hostRequest';
import type { Logger } from './interfaces';
import { noopLogger } from './interfaces';

export type HostRequestHandlers = Record<
  string,
  (req: HostRequest, sessionDir: string) => Promise<string> | string
>;

export type HostRequestHandlerOptions = {
  storageRoot: string;
  handlers: HostRequestHandlers;
  // 이 호스트가 그 세션을 쥐고 있는지. 기본은 owner.json의 pid가 우리 것인지 본다.
  ownsSession?: (sessionDir: string) => Promise<boolean>;
  logger?: Logger;
};

async function defaultOwnsSession(sessionDir: string): Promise<boolean> {
  const owner = await readOwner(sessionDir);
  return !!owner && owner.pid === process.pid;
}

// 요청 큐 폴더가 비어 있지 않은 세션 폴더들. 깊이가 고정이라 훑는 비용이 세션 수에 비례한다.
async function sessionDirsWithQueue(storageRoot: string): Promise<string[]> {
  const out: string[] = [];
  const workspacesRoot = join(storageRoot, 'workspaces');
  let workspaces: string[];
  try {
    workspaces = await fsp.readdir(workspacesRoot);
  } catch {
    return out;
  }
  for (const ws of workspaces) {
    const sessionsRoot = join(workspacesRoot, ws, 'sessions');
    let sessions: string[];
    try {
      sessions = await fsp.readdir(sessionsRoot);
    } catch {
      continue;
    }
    for (const sid of sessions) {
      const dir = join(sessionsRoot, sid);
      try {
        if ((await fsp.readdir(hostRequestsDir(dir))).length > 0) out.push(dir);
      } catch {
        /* 큐 폴더 없음 */
      }
    }
  }
  return out;
}

// 안전한 이름의 대기 요청 id들. 안전하지 않은 이름과 tmp 파일은 건너뛴다.
async function queuedIds(dir: string): Promise<string[]> {
  let names: string[];
  try {
    names = await fsp.readdir(hostRequestsDir(dir));
  } catch {
    return [];
  }
  const ids: string[] = [];
  for (const name of names) {
    if (!name.endsWith(HOST_REQ_SUFFIX)) continue;
    const id = name.slice(0, -HOST_REQ_SUFFIX.length);
    if (isSafeHostRequestId(id)) ids.push(id);
  }
  return ids;
}

export interface HostRequestHandler extends SessionFileWatcher {
  /**
   * 지금 쌓여 있는 요청을 한 번 훑는다. 감시는 켜진 뒤 생긴 요청만 알리므로, 이 창이 뜨기 전에 놓인
   * 요청(닫힌 창의 보드 카드를 눌러 이 창이 새로 열린 경우)은 이것으로 집는다.
   */
  drainNow(): void;
}

export function startHostRequestHandler(opts: HostRequestHandlerOptions): HostRequestHandler {
  const log = opts.logger ?? noopLogger;
  const owns = opts.ownsSession ?? defaultOwnsSession;

  async function run(req: HostRequest, dir: string): Promise<HostResult> {
    const handler = opts.handlers[req.kind];
    if (!handler) {
      return { id: req.id, ok: false, output: `알 수 없는 요청 종류: ${req.kind}`, at: Date.now() };
    }
    try {
      return { id: req.id, ok: true, output: await handler(req, dir), at: Date.now() };
    } catch (err) {
      const msg = err instanceof Error ? err.message : String(err);
      return { id: req.id, ok: false, output: msg, at: Date.now() };
    }
  }

  // 한 세션의 대기 요청을 모두 집어 `at` 순서로 처리한다.
  async function processSession(dir: string): Promise<void> {
    await sweepHostRequestFiles(dir);
    const claimed: HostRequest[] = [];
    for (const id of await queuedIds(dir)) {
      const req = await claimHostRequest(dir, id);
      if (req) claimed.push(req); // 못 집었으면 남이 먼저 집었다
    }
    claimed.sort((a, b) => (a.at - b.at) || (a.id < b.id ? -1 : a.id > b.id ? 1 : 0));
    for (const req of claimed) {
      // 앞선 요청이 오래 걸려 보내는 쪽이 이미 포기했으면 실행하지 않고 답장도 쓰지 않는다.
      if (isHostRequestExpired(req)) {
        await discardHostRequest(dir, req.id);
        continue;
      }
      await completeHostRequest(dir, await run(req, dir));
    }
  }

  // 세션마다 한 번에 하나의 처리 루프만 돈다. 처리 중에 또 불리면 표시만 해 두고, 루프가 끝나기 전에
  // 새로 쌓인 요청을 다시 훑는다. 그래서 같은 세션의 요청이 서로 겹쳐 처리되지 않는다.
  const active = new Map<string, { again: boolean }>();

  async function drainSession(dir: string): Promise<void> {
    const running = active.get(dir);
    if (running) {
      running.again = true;
      return;
    }
    const state = { again: false };
    active.set(dir, state);
    try {
      do {
        state.again = false;
        await processSession(dir);
      } while (state.again);
    } finally {
      active.delete(dir);
    }
  }

  async function drain(): Promise<void> {
    const dirs = await sessionDirsWithQueue(opts.storageRoot);
    await Promise.all(
      dirs.map(async (dir) => {
        if (!(await owns(dir))) return; // 남의 세션이다 — 그 호스트가 집는다
        await drainSession(dir);
      }),
    );
  }

  const drainLogged = (): void => {
    void drain().catch((err) => log.warn(`hostRequestHandler: ${String(err)}`));
  };
  const watcher = createSessionFileWatcher({
    root: opts.storageRoot,
    filenames: [HOST_REQ_SUFFIX],
    onChange: drainLogged,
    logger: { warn: (m, e) => log.warn(`${m} ${e ? String(e) : ''}`) },
  });
  return { stop: () => watcher.stop(), drainNow: drainLogged };
}

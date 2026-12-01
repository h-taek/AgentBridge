// 호스트 핸드셰이크 통로 (0.5.0 3단계 W6, B-5; 0.10.0에서 큐로 바뀜).
//
// CLI가 혼자 못 하는 일을 호스트에게 넘기는 자리다. 지금 이 통로를 타는 것은 `status`의 왕복
// 확인 하나이고, PTY를 만지는 넷(agent start·send·stop·close)은 4단계에서 종류로 더한다.
// 그래서 여기서 정하는 것은 요청 목록이 아니라 봉투다.
//
// 소켓이나 포트를 세우지 않는다. 얻는 것은 지연 없는 스트리밍인데 스트리밍할 것이 없고,
// 대신 잔재 정리와 bind 경합과 창이 둘일 때 누가 여는지를 전부 새로 정해야 한다.
//
// 요청은 세션 폴더에 놓이고 **그 세션을 소유한 호스트**만 집는다. 세션마다 소유 기록이 이미
// 있고, PTY를 만지는 요청은 그 PTY를 쥔 쪽만 처리할 수 있다. 창이 둘이면 먼저 원자적으로
// 집는 쪽이 이긴다 — 집기는 rename이라 진 쪽은 ENOENT를 받는다. 선점 규칙을 새로 만들지 않는다.
//
// 큐다. 예전에는 세션당 요청 자리가 하나였고 보내는 쪽이 자리를 잡기 전에 남은 답장을 지웠다.
// 요청자가 세션 CLI 하나뿐일 때만 안전한 구조였다. 열린 창 덱이 같은 세션에 요청하는 두 번째
// 요청자가 되면서, 그 세션 명령이 아직 가져가지 않은 답장을 덱이 지울 수 있게 됐다. 그래서
// 요청마다 파일 하나로 나눈다: `<세션 폴더>/host-requests/` 아래에 요청 `<id>.req.json`,
// 집은 요청 `<id>.claimed.json`, 답장 `<id>.res.json`. 보내는 쪽은 자기 id의 파일만 만들고
// 읽고 지우므로 서로 부딪히지 않는다. 옛 단일 자리 파일(host-request.json 등)은 더 읽지 않는다.
//
// id는 파일 이름이 되므로 글자·숫자·점·밑줄·하이픈만 쓴다(isSafeHostRequestId). 안 맞으면 보내는
// 쪽이 파일을 만들지 않고 실패로 돌려주고, 처리기는 그런 이름의 파일을 무시한다.

import { promises as fsp } from 'fs';
import { join } from 'path';

export const HOST_REQUESTS_DIRNAME = 'host-requests';
export const HOST_REQ_SUFFIX = '.req.json';
export const HOST_CLAIMED_SUFFIX = '.claimed.json';
export const HOST_RES_SUFFIX = '.res.json';

// 기다림에는 시한을 둔다. 호스트가 요청을 집고 그 안에서 죽으면 결과가 영영 안 오고, 시한이
// 없으면 CLI가 멈추고 모델의 턴이 안 끝나고 사용자는 멈춘 화면을 본다.
export const HOST_REQUEST_TIMEOUT_MS = 10_000;
const POLL_MS = 50;

// status가 배선이 실제로 도는지 확인하는 데 쓴다 — 파일이 제자리에 있는 것과 배선이 도는 것은
// 다른 사실이고, 후자를 확인하는 자리가 거기뿐이다.
export const HOST_PING = 'status-ping';

// PTY를 만지는 넷 (0.5.0 4단계, B-5). CLI가 혼자 못 하는 일이다 — PTY를 만드는 것과 화면에
// 그리는 것과 출력을 기록하는 것이 한 객체 안에 묶여 있어, CLI가 따로 띄우면 그리는 주체도
// 읽는 주체도 없는 자식이 남는다.
export const HOST_AGENT_START = 'agent-start';
export const HOST_AGENT_SEND = 'agent-send';
export const HOST_AGENT_STOP = 'agent-stop';
export const HOST_AGENT_CLOSE = 'agent-close';

// PTY는 안 만지지만 workspace.json을 쓰는 것 (0.5.0 5단계, B-9). 그 파일의 소유자는 익스텐션이라
// CLI가 직접 쓰면 익스텐션이 들고 있는 값과 덮어쓰기 경합이 난다.
export const HOST_AGENT_MERGE = 'agent-merge';

// 모델 목록 조회 (0.8.0). CLI는 메인 하니스의 셸 샌드박스를 물려받으므로 호스트에서 하니스를 띄운다.
export const HOST_AGENT_MODELS = 'agent-models';

// PTY도 workspace.json도 안 건드리지만 화면을 갱신해야 하는 것 (0.5.0 6단계 후속).
// 제안 큐 파일은 CLI도 쓸 수 있다. 호스트를 거치는 이유는 쓴 것이 그 자리에서 보이게 하려는
// 것이다 — 뱃지와 목록을 쥔 쪽이 곧 쓰는 쪽이 되면 통지가 따로 필요 없다.
export const HOST_MEMORY_WRITE = 'memory-write';

// 모델이 부르는 새 메인 세션 (0.9.0 spec/02). PTY를 만들고 탭을 여는 일이라 CLI가 혼자 못 한다.
export const HOST_SESSION_NEW = 'session-new';

// 보드에서 다른 창의 세션을 눌렀을 때 그 세션 탭을 앞으로 가져오고, 닫힌 세션이면 연다 (0.10.0).
// 창이 없는 워크스페이스면 보내는 쪽이 그 폴더를 새 창으로 열므로, 창이 뜨는 동안 기다리게 긴 시한을 쓴다.
export const HOST_SESSION_REVEAL = 'session-reveal';

// 보드에서 다른 창 세션의 이름을 고쳤을 때 그 창이 탭 제목과 왼쪽 목록을 갱신한다 (0.10.0 spec/05 §8).
// 이름은 보낸 쪽이 workspace.json에 이미 썼다. 받는 쪽은 화면만 고친다.
export const HOST_SESSION_TITLE = 'session-title';

// 종류별 시한. PTY를 만들거나 git을 부르거나 하니스 모델 목록을 조회하는 것은 다른 것보다 오래 걸린다.
const LONG_KINDS = new Set<string>([
  HOST_AGENT_START,
  HOST_AGENT_CLOSE,
  HOST_AGENT_MERGE,
  HOST_AGENT_MODELS,
  HOST_SESSION_NEW,
  HOST_SESSION_REVEAL,
]);
const LONG_TIMEOUT_MS = 30_000;

export function timeoutForKind(kind: string): number {
  return LONG_KINDS.has(kind) ? LONG_TIMEOUT_MS : HOST_REQUEST_TIMEOUT_MS;
}

export type HostRequest = { id: string; kind: string; at: number; payload?: unknown };
export type HostResult = { id: string; ok: boolean; output: string; at: number };

// 파일 이름에 쓸 수 있는 id. 첫 글자는 점이 아니어야 해서 '.'·'..'과 숨김 파일 이름이 안 된다.
const SAFE_ID = /^[A-Za-z0-9_-][A-Za-z0-9._-]{0,127}$/;
export function isSafeHostRequestId(id: unknown): id is string {
  return typeof id === 'string' && SAFE_ID.test(id);
}

export function hostRequestsDir(sessionDir: string): string {
  return join(sessionDir, HOST_REQUESTS_DIRNAME);
}
export function hostRequestPath(sessionDir: string, id: string): string {
  return join(hostRequestsDir(sessionDir), `${id}${HOST_REQ_SUFFIX}`);
}
export function hostClaimedPath(sessionDir: string, id: string): string {
  return join(hostRequestsDir(sessionDir), `${id}${HOST_CLAIMED_SUFFIX}`);
}
export function hostResultPath(sessionDir: string, id: string): string {
  return join(hostRequestsDir(sessionDir), `${id}${HOST_RES_SUFFIX}`);
}

async function readJson<T>(path: string): Promise<T | null> {
  try {
    return JSON.parse(await fsp.readFile(path, 'utf8')) as T;
  } catch {
    return null;
  }
}

async function atomicWrite(path: string, value: unknown): Promise<void> {
  const tmp = `${path}.${process.pid}.${Date.now()}.tmp`;
  await fsp.writeFile(tmp, JSON.stringify(value), 'utf8');
  await fsp.rename(tmp, path);
}

// 지웠으면 true, 이미 없거나 실패했으면 false.
async function unlinkQuiet(path: string): Promise<boolean> {
  try {
    await fsp.unlink(path);
    return true;
  } catch {
    /* 이미 없음 */
    return false;
  }
}

// ─── CLI 쪽 ─────────────────────────────────────────────────────────────

export type SendOptions = {
  timeoutMs?: number;
  now?: () => number;
  sleep?: (ms: number) => Promise<void>;
};

const defaultSleep = (ms: number): Promise<void> => new Promise((r) => setTimeout(r, ms));

// 요청을 놓고 결과를 기다린다. 시한을 넘기면 실패로 끝내고 무엇을 시켰는지 출력에 남긴다 —
// 모델이 다시 부를지 판단할 수 있어야 한다.
export async function sendHostRequest(
  sessionDir: string,
  request: HostRequest,
  opts: SendOptions = {},
): Promise<HostResult> {
  const timeoutMs = opts.timeoutMs ?? timeoutForKind(request.kind);
  const now = opts.now ?? Date.now;
  const sleep = opts.sleep ?? defaultSleep;
  if (!isSafeHostRequestId(request.id)) {
    // 파일 이름이 될 수 없는 id는 고쳐 쓰지 않고 거절한다. 고치면 답장 id가 요청 id와 달라진다.
    return {
      id: request.id,
      ok: false,
      output: `요청 id가 파일 이름으로 쓸 수 없는 형태다 (${request.kind}).`,
      at: now(),
    };
  }
  const reqPath = hostRequestPath(sessionDir, request.id);
  const resPath = hostResultPath(sessionDir, request.id);

  // 자기 요청을 tmp에 쓰고 rename으로 놓는다. tmp 이름은 .tmp로 끝나 처리기가 반쯤 쓴 파일을 보지 못한다.
  await fsp.mkdir(hostRequestsDir(sessionDir), { recursive: true });
  await atomicWrite(reqPath, request);

  const deadline = now() + timeoutMs;
  while (now() < deadline) {
    const result = await readJson<HostResult>(resPath);
    if (result && result.id === request.id) {
      await unlinkQuiet(resPath);
      return result;
    }
    await sleep(POLL_MS);
  }

  // 아직 안 집힌 자기 요청만 치운다. 집힌 뒤 호스트가 죽은 경우의 잔재는 처리기의 청소가 치운다.
  // 지우는 데 성공했으면 아무 창도 집지 않은 것이라 실행되지 않았다(집힌 요청은 .claimed.json으로 옮겨져 이 이름이 없다).
  // 안 집히는 이유는 둘이다: 소유 창이 앞선 요청을 처리하느라 바쁘거나, 이 큐를 읽지 않는 옛 확장을 돌리고 있다.
  // 없거나 지우지 못했으면 호스트가 집었으므로 실행됐을 수 있다.
  const unclaimed = await unlinkQuiet(reqPath);
  return {
    id: request.id,
    ok: false,
    output: unclaimed
      ? `어느 창도 요청을 집지 않아 실행되지 않았다 (${request.kind}). 다시 시도해도 된다. 계속 이러면 이 세션이 열린 창을 다시 불러온다.`
      : `호스트가 요청을 받았지만 ${timeoutMs}ms 안에 답하지 않았다 (${request.kind}). 실행됐을 수 있으니 결과를 확인한 뒤 다시 시도한다.`,
    at: now(),
  };
}

// ─── 호스트 쪽 ───────────────────────────────────────────────────────────

// 요청 하나를 원자적으로 집는다. 창이 둘이거나 처리가 겹쳐도 rename에 성공한 쪽만 내용을 받는다.
export async function claimHostRequest(sessionDir: string, id: string): Promise<HostRequest | null> {
  if (!isSafeHostRequestId(id)) return null;
  const claimed = hostClaimedPath(sessionDir, id);
  try {
    await fsp.rename(hostRequestPath(sessionDir, id), claimed);
  } catch {
    return null; // 없거나 남이 먼저 집었다
  }
  const req = await readJson<HostRequest>(claimed);
  // 파일 이름의 id와 내용의 id가 다르면 답장을 이어 줄 수 없다 — 버린다.
  if (!req || req.id !== id) {
    await unlinkQuiet(claimed);
    return null;
  }
  return req;
}

export async function completeHostRequest(
  sessionDir: string,
  result: HostResult,
): Promise<void> {
  if (!isSafeHostRequestId(result.id)) return;
  await atomicWrite(hostResultPath(sessionDir, result.id), result);
  await unlinkQuiet(hostClaimedPath(sessionDir, result.id));
}

// 보내는 쪽이 이미 포기한 요청인지. 시한이 지난 요청은 아무도 답장을 기다리지 않으므로 실행하면 안 된다.
export function isHostRequestExpired(req: HostRequest, now: number = Date.now()): boolean {
  return now - req.at > timeoutForKind(req.kind);
}

// 집은 요청을 실행하지 않고 버린다. 답장도 쓰지 않는다.
export async function discardHostRequest(sessionDir: string, id: string): Promise<void> {
  if (!isSafeHostRequestId(id)) return;
  await unlinkQuiet(hostClaimedPath(sessionDir, id));
}

// 답장·집은 파일·안 집힌 요청의 보관 한도. 보내는 쪽의 가장 긴 시한(LONG_TIMEOUT_MS, 30초)의 네 배다.
// 그 시간이 지나면 보내는 쪽은 이미 포기했으니 답장을 가져갈 사람이 없고, 처리 중에 죽은 호스트의
// 집은 파일도 더 기다릴 이유가 없다. 두 배(60초)면 하한은 되지만, 느린 처리기가 시한 뒤에 답장을
// 쓰는 경우와 시계·mtime 오차를 넉넉히 덮도록 네 배를 잡았다. 호출자가 시한을 늘리면 같이 늘린다.
export const HOST_REQUEST_SWEEP_AGE_MS = LONG_TIMEOUT_MS * 4;

// 오래된 답장(.res.json)·집은 파일(.claimed.json)·안 집힌 요청(.req.json)을 지운다. 안 집힌 요청은
// 평소엔 보내는 쪽이 시한에 치우지만, 보내는 쪽이 죽었으면 남으므로 한도를 넘긴 것은 여기서 치운다.
// 나이는 파일 mtime으로 잰다.
export async function sweepHostRequestFiles(
  sessionDir: string,
  opts: { now?: number; maxAgeMs?: number } = {},
): Promise<number> {
  const now = opts.now ?? Date.now();
  const maxAge = opts.maxAgeMs ?? HOST_REQUEST_SWEEP_AGE_MS;
  const dir = hostRequestsDir(sessionDir);
  let names: string[];
  try {
    names = await fsp.readdir(dir);
  } catch {
    return 0;
  }
  let removed = 0;
  for (const name of names) {
    const suffix = [HOST_RES_SUFFIX, HOST_CLAIMED_SUFFIX, HOST_REQ_SUFFIX].find((x) => name.endsWith(x));
    const id = suffix ? name.slice(0, -suffix.length) : null;
    if (id === null || !isSafeHostRequestId(id)) continue;
    try {
      const st = await fsp.stat(join(dir, name));
      if (now - st.mtimeMs <= maxAge) continue;
      await fsp.unlink(join(dir, name));
      removed += 1;
    } catch {
      /* 이미 없음 */
    }
  }
  return removed;
}

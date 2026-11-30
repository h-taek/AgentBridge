// 서브에이전트 명령 여섯 (0.5.0 4단계 W4, B-5·B-6).
//
// 두 갈래로 갈린다. 기준은 PTY를 만지느냐다.
//   호스트를 부르는 것: start·send·stop·close  — PTY를 만들고 입력하고 끝낸다
//   혼자 끝내는 것:     list·read·check        — 우리 폴더의 파일만 읽는다
// 이 구분은 내부의 것이라 모델이 읽는 명령 목록에는 드러나지 않는다.
//
// 출력은 사람이 읽는 텍스트다(B-5). 소비자가 모델이라 그대로 맥락에 들어가는 편이 낫다.

import { promises as fsp } from 'fs';
import { join } from 'path';
import type { CliKind } from '../shared/cli';
import { readAllTurns } from '../turnsStore';
import {
  computeSessionActivity,
  readSessionActivityInputs,
  type SessionActivity,
} from '../sessionStatus';
import { isUnread, markReported } from '../agent/reportState';
import { resolveTreePath } from '../agent/cleanup';
import { subagentDiff, truncatePatch, PATCH_LIMIT_BYTES } from '../agent/diffMerge';
import { renderScreen, type RenderedScreen } from '../screenReplay';
import {
  sendHostRequest,
  HOST_AGENT_START,
  HOST_AGENT_SEND,
  HOST_AGENT_STOP,
  HOST_AGENT_CLOSE,
  HOST_AGENT_MERGE,
  HOST_AGENT_MODELS,
  HOST_SESSION_NEW,
  type HostRequest,
} from '../hostRequest';

// `--wait`의 기본 상한. 1분인 이유는 백그라운드로 던지지 않은 메인도 하니스의 셸 도구 제한
// 안에서 우리 반환을 받게 하기 위해서다. 긴 서브를 백그라운드로 던진 메인은 `--for`로 늘린다.
export const DEFAULT_WAIT_SEC = 60;
const WAIT_POLL_MS = 1000;

// ─── 레코드에서 서브를 모은다 ────────────────────────────────────────────

interface SessionRecord {
  sessionId: string;
  model: CliKind;
  closedAt: string | null;
  title?: string;
  parentSessionId?: string;
  agentName?: string;
  cleanedAt?: string;
  subModel?: string;
  subEffort?: string;
}

export interface SubRow {
  name: string;
  sessionId: string;
  model: CliKind;
  subModel?: string;
  subEffort?: string;
  title: string;
  closed: boolean;
  unread: boolean;
  // 관측한 활동. 트리의 행 표시와 같은 판정을 쓴다 — 우리가 따로 매기는 값이 아니다(B-2).
  activity: SessionActivity;
  // 승인 대기일 때 그 대기가 시작된 시각(permission-wait.json의 at). 같은 대기를 한 번만 알리는 기준이다.
  waitAt?: number;
}

async function readSessions(wsDir: string): Promise<SessionRecord[]> {
  try {
    const raw = await fsp.readFile(join(wsDir, 'workspace.json'), 'utf8');
    const parsed = JSON.parse(raw) as { sessions?: SessionRecord[] };
    return Array.isArray(parsed.sessions) ? parsed.sessions : [];
  } catch {
    return [];
  }
}

// 사용자가 지정한 프로젝트 폴더. 서브가 원본에서 돌았으면 여기가 그 서브의 작업 폴더다.
async function readWorkspacePath(wsDir: string): Promise<string> {
  const raw = await fsp.readFile(join(wsDir, 'workspace.json'), 'utf8');
  const parsed = JSON.parse(raw) as { workspacePath?: string };
  if (!parsed.workspacePath) throw new Error('이 프로젝트의 폴더 경로를 알 수 없다');
  return parsed.workspacePath;
}

// 부르는 세션의 자식만 본다. 남의 서브는 목록에도 안 나오고 만질 수도 없다.
export async function listSubs(wsDir: string, callerSessionId: string): Promise<SubRow[]> {
  const sessions = await readSessions(wsDir);
  // 정리된 서브는 목록에서 뺀다. 레코드는 이름 이력으로만 남는다 (0.5.0 B-7).
  const mine = sessions.filter(
    (s) => s.parentSessionId === callerSessionId && s.agentName && !s.cleanedAt,
  );
  return Promise.all(
    mine.map(async (s) => {
      const closed = s.closedAt !== null;
      // 닫힌 세션에는 상태가 없다 — PTY가 죽었으므로 진행 중일 수도 뒤늦게 완료될 수도 없다.
      let activity: SessionActivity = 'idle';
      let waitAt: number | undefined;
      if (!closed) {
        const inputs = await readSessionActivityInputs(wsDir, s.sessionId);
        activity = computeSessionActivity(inputs, Date.now());
        if (activity === 'waiting') waitAt = inputs.waitAt;
      }
      return {
        name: s.agentName as string,
        sessionId: s.sessionId,
        model: s.model,
        ...(s.subModel ? { subModel: s.subModel } : {}),
        ...(s.subEffort ? { subEffort: s.subEffort } : {}),
        title: s.title ?? s.model,
        closed,
        unread: await isUnread(wsDir, s.sessionId),
        activity,
        ...(waitAt !== undefined ? { waitAt } : {}),
      };
    }),
  );
}

async function findSub(wsDir: string, callerSessionId: string, name: string): Promise<SubRow> {
  const subs = await listSubs(wsDir, callerSessionId);
  const found = subs.find((s) => s.name === name);
  if (!found) {
    const known = subs.map((s) => s.name).join(', ') || '(없음)';
    throw new Error(`그런 서브가 없다: ${name}. 지금 있는 것: ${known}`);
  }
  return found;
}

// ─── list ───────────────────────────────────────────────────────────────

// 상태 문구. '모름'은 우리가 더는 말할 수 없게 된 자리다 — 출력이 한참 멈췄거나 프로세스가
// 사라졌는데 완료 신호가 없는 경우가 함께 들어간다(B-2). 사용자가 턴을 끊었을 때가 여기 걸린다.
function stateText(s: SubRow): string {
  if (s.closed) return '끝남';
  switch (s.activity) {
    case 'running':
      return '도는 중';
    case 'waiting':
      return '승인 대기';
    case 'unknown':
      return '모름 — 출력이 멈춘 지 오래다. 끊겼을 수 있으니 열어 보거나 지침을 다시 보낸다';
    case 'done':
      return '턴 끝남';
    default:
      return '노는 중';
  }
}

/**
 * 서브의 하니스·모델·effort를 괄호 안 목록 문구로 묶는다.
 * 상태 문구가 오면 같은 괄호 뒤쪽에 붙인다 (`(claude, opus, high, 도는 중)`).
 */
export function formatSubLabel(
  sub: { model: CliKind; subModel?: string; subEffort?: string },
  state?: string,
): string {
  const parts: string[] = [sub.model];
  if (sub.subModel) {
    parts.push(sub.subModel);
    if (sub.subEffort) parts.push(sub.subEffort);
  }
  if (state) parts.push(state);
  return `(${parts.join(', ')})`;
}

function rowLine(s: SubRow): string {
  const mark = s.unread ? '  · 안 읽은 보고 있음' : '';
  return `  ${s.name}  ${formatSubLabel(s, stateText(s))}  ${s.title}${mark}`;
}

export async function agentList(wsDir: string, callerSessionId: string): Promise<string> {
  const subs = await listSubs(wsDir, callerSessionId);
  if (subs.length === 0) return '띄운 서브가 없다.';
  return [`## 서브 ${subs.length}개`, '', ...subs.map(rowLine)].join('\n');
}

// ─── read ───────────────────────────────────────────────────────────────

export interface ReadOptions {
  lastN?: number;
  screen?: boolean;
}

function formatScreenSection(screen: RenderedScreen | null): string {
  if (!screen || !screen.text) return '화면 기록이 없다';
  return `### 지금 화면 (${screen.cols}×${screen.rows})\n\n${screen.text}`;
}

// 서브의 기록은 그 세션 폴더에 쌓인다(B-8). 사용자가 서브에 직접 건 말도 여기 들어 있다.
export async function agentRead(
  wsDir: string,
  callerSessionId: string,
  name: string,
  lastNOrOpts?: number | ReadOptions,
): Promise<string> {
  const opts: ReadOptions =
    typeof lastNOrOpts === 'number' ? { lastN: lastNOrOpts } : (lastNOrOpts ?? {});
  if (opts.screen && opts.lastN !== undefined) {
    throw new Error('--screen은 --last와 함께 쓰지 않는다');
  }

  const sub = await findSub(wsDir, callerSessionId, name);
  const sessionDir = join(wsDir, 'sessions', sub.sessionId);

  // 읽음 표시를 쓰는 것은 이 명령뿐이다. 대기의 반환이 끄면 그 직후 턴이 중단됐을 때 알림이
  // 어디에도 다시 나타나지 않는다 — 실제로 가져간 시점에 꺼야 읽기 전까지 리마인드가 붙는다.
  await markReported(wsDir, sub.sessionId);

  if (opts.screen) {
    return formatScreenSection(await renderScreen(sessionDir));
  }

  const all = await readAllTurns(sessionDir);
  if (all.length === 0) {
    const head = `${name}: 아직 기록된 턴이 없다.${sub.closed ? ' 세션은 이미 끝났다.' : ''}`;
    return `${head}\n\n${formatScreenSection(await renderScreen(sessionDir))}`;
  }

  const turns = typeof opts.lastN === 'number' ? all.slice(-opts.lastN) : all;
  const lines = [`## ${name} (${sub.model}) 의 기록 — ${turns.length}턴, 오래된 것부터`, ''];
  for (const t of turns) {
    lines.push(`[${t.completedAt || ''}]`);
    lines.push(`user: ${t.user || ''}`);
    lines.push(`assistant: ${t.assistantBody || ''}`);
    lines.push('');
  }

  // `--last`로 잘랐더라도 빈 답 여부는 기록 전체의 마지막 턴으로 본다.
  const lastTurn = all[all.length - 1];
  const emptyReply = (lastTurn.assistantBody ?? '').trim() === '';
  const activeOrUnknown =
    sub.activity === 'running' || sub.activity === 'unknown' || sub.activity === 'waiting';
  if (emptyReply || activeOrUnknown) {
    lines.push(formatScreenSection(await renderScreen(sessionDir)));
  }

  return lines.join('\n');
}

// ─── diff ───────────────────────────────────────────────────────────────

export interface DiffOptions {
  // 요약만. 패치 전문이 필요 없을 때 맥락을 아끼는 자리다.
  statOnly?: boolean;
}

// 검수는 대조다 — 서브가 무엇을 했다고 말하는지(read)와 무엇이 실제로 바뀌었는지(diff)를
// 나란히 놓는 것이 그것이다(B-9). 격리 여부는 폴더의 존재로 갈리고 우리가 적어두지 않는다.
export async function agentDiff(
  wsDir: string,
  callerSessionId: string,
  name: string,
  opts: DiffOptions = {},
): Promise<string> {
  const sub = await findSub(wsDir, callerSessionId, name);
  const repoPath = await readWorkspacePath(wsDir);
  const diff = await subagentDiff(repoPath, resolveTreePath(wsDir, name));

  if (diff.files.length === 0) {
    return `${name}: 바뀐 파일이 없다.${diff.isolated ? '' : ' 원본 폴더에서 돌았으므로 파일을 안 고치는 일이었을 수 있다.'}`;
  }

  const head = diff.isolated
    ? `## ${name} (${sub.model}) 의 변경 — 격리 worktree, 분기점 ${(diff.base ?? '').slice(0, 8)} 이후 전체`
    : `## ${name} (${sub.model}) 의 변경 — 원본 폴더의 지금 상태. 이 서브가 아니라 너와 사용자가 고친 것도 함께 들어 있다`;

  const lines = [head, '', diff.stat];
  if (opts.statOnly) return lines.join('\n');

  const cut = truncatePatch(diff.patch);
  lines.push('', cut.patch);
  if (cut.omitted.length > 0) {
    lines.push(
      '',
      `— 패치가 상한(${PATCH_LIMIT_BYTES}바이트)을 넘어 여기서 잘랐다. 안 실린 파일 ${cut.omitted.length}개: ${cut.omitted.join(', ')}`,
    );
  }
  return lines.join('\n');
}

// ─── check ──────────────────────────────────────────────────────────────

export interface CheckOptions {
  wait?: boolean;
  forSec?: number;
  now?: () => number;
  sleep?: (ms: number) => Promise<void>;
}

const defaultSleep = (ms: number): Promise<void> => new Promise((r) => setTimeout(r, ms));

function renderWoke(done: SubRow[], stuck: SubRow[], waiting: SubRow[]): string {
  const lines: string[] = [];
  if (done.length > 0) {
    lines.push(`## 끝난 서브 ${done.length}개`, '');
    for (const s of done) lines.push(`  ${s.name}  ${formatSubLabel(s)}  ${s.title}`);
    lines.push('', '`agent read <이름>`으로 보고를 읽는다.');
  }
  if (waiting.length > 0) {
    if (lines.length > 0) lines.push('');
    lines.push(`## 사용자 승인을 기다리는 서브 ${waiting.length}개`, '');
    for (const s of waiting) lines.push(`  ${s.name}  ${formatSubLabel(s)}  ${s.title}`);
    lines.push(
      '',
      '서브가 자기 탭에서 도구 실행에 대한 사용자의 승인을 기다리고 있다.',
      '이 서브에는 `agent send`를 쓰지 않는다. send는 끝에 Enter를 누르고, 승인 창에서 Enter는 기본값(허용)을',
      '골라 사용자가 보지 못한 실행을 승인해 버릴 수 있다.',
      '사용자에게 어느 서브가 승인을 기다리는지 알린다. 승인이 끝나 도는 중으로 돌아온 뒤에 다룬다.',
    );
  }
  if (stuck.length > 0) {
    if (lines.length > 0) lines.push('');
    lines.push(`## 상태를 알 수 없는 서브 ${stuck.length}개`, '');
    for (const s of stuck) lines.push(`  ${s.name}  ${formatSubLabel(s)}  ${s.title}`);
    lines.push(
      '',
      '완료 신호 없이 출력이 멈춘 지 오래다. 사용자가 턴을 끊었거나 서브가 막혀 있을 수 있다.',
      '`agent read <이름>`으로 어디까지 갔는지 보고, 이어서 시킬 것이 있으면 `agent send`,',
      '아니면 `agent close`로 정리한다.',
    );
  }
  return lines.join('\n');
}

// 빈손으로 돌아오는 것은 두 가지를 가리지 않는다 — 아직 일하는 중일 수도, 신호 없이 끝났을
// 수도 있다. 그래서 가르는 재료를 함께 낸다(B-6). 판단은 메인이 한다.
async function renderEmpty(wsDir: string, subs: SubRow[], waited: boolean): Promise<string> {
  if (subs.length === 0) return '띄운 서브가 없다.';
  const lines = [waited ? '기다리는 동안 끝난 서브가 없다.' : '끝났는데 안 읽은 서브가 없다.', ''];
  for (const s of subs) {
    lines.push(`  ${s.name}  ${formatSubLabel(s, stateText(s))}`);
    if (s.closed) {
      const screen = await renderScreen(join(wsDir, 'sessions', s.sessionId));
      if (screen && screen.text) {
        lines.push(`    — 완료 신호 없이 끝났다. 지금 화면 (${screen.cols}×${screen.rows}):`);
        for (const l of screen.text.split('\n')) lines.push(`      ${l}`);
      } else {
        lines.push('    — 완료 신호 없이 끝났다. 화면 기록이 없다.');
      }
    }
  }
  return lines.join('\n');
}

// 대기를 깨우는 것은 셋이다. 끝난 서브, 사용자 승인을 기다리는 서브, 우리가 더는 상태를 말할 수
// 없게 된 서브.
//
// 끝나지 않은 채 멈춘 서브가 필요한 이유는 사용자가 턴을 끊었을 때 완료 신호가 안 오기 때문이다.
// 그 경우 끝난 것이 없으므로 대기는 상한까지 돌고, 메인은 아무 일도 없었던 것처럼 다시 기다린다.
// 승인 대기는 막힌 것이 아니라 사용자 차례이므로 따로 가른다 — 같은 대기(waitAt)는 한 번만 깨운다.
// 볼 것이 생겼다는 점에서 셋은 같고, 무엇을 할지는 메인이 정한다(B-6).
function wakers(
  subs: SubRow[],
  reportedWaitAt?: Map<string, number>,
): { done: SubRow[]; stuck: SubRow[]; waiting: SubRow[] } {
  return {
    done: subs.filter((s) => s.unread),
    stuck: subs.filter((s) => !s.unread && s.activity === 'unknown'),
    waiting: subs.filter((s) => {
      if (s.activity !== 'waiting') return false;
      const seen = reportedWaitAt?.get(s.sessionId);
      return seen === undefined || s.waitAt === undefined || s.waitAt > seen;
    }),
  };
}

// 승인 대기를 메인에게 알린 시각. 세션 폴더의 작은 파일 하나다 — --wait가 같은 대기로 다시 깨지 않게 한다.
const WAIT_REPORTED_FILENAME = 'permission-wait-reported.json';

function waitReportedPath(wsDir: string, sessionId: string): string {
  return join(wsDir, 'sessions', sessionId, WAIT_REPORTED_FILENAME);
}

async function readWaitReported(wsDir: string, sessionId: string): Promise<number | undefined> {
  try {
    const obj = JSON.parse(await fsp.readFile(waitReportedPath(wsDir, sessionId), 'utf8')) as { at?: unknown };
    return typeof obj.at === 'number' && Number.isFinite(obj.at) ? obj.at : undefined;
  } catch {
    return undefined;
  }
}

async function markWaitReported(wsDir: string, sessionId: string, at: number): Promise<void> {
  const target = waitReportedPath(wsDir, sessionId);
  const tmp = `${target}.${process.pid}.${Date.now()}.tmp`;
  try {
    await fsp.mkdir(join(wsDir, 'sessions', sessionId), { recursive: true });
    await fsp.writeFile(tmp, JSON.stringify({ at }), 'utf8');
    await fsp.rename(tmp, target);
  } catch {
    /* 기록하지 못하면 다음 대기에서 한 번 더 깨울 뿐이다 */
  }
}

async function loadReportedWaitAt(wsDir: string, subs: SubRow[]): Promise<Map<string, number>> {
  const out = new Map<string, number>();
  await Promise.all(
    subs
      .filter((s) => s.activity === 'waiting')
      .map(async (s) => {
        const at = await readWaitReported(wsDir, s.sessionId);
        if (at !== undefined) out.set(s.sessionId, at);
      }),
  );
  return out;
}

// 깨운 결과를 문장으로 만들고, 알린 승인 대기를 기록한다.
async function wakeText(
  wsDir: string,
  woke: { done: SubRow[]; stuck: SubRow[]; waiting: SubRow[] },
): Promise<string> {
  await Promise.all(
    woke.waiting.map((s) => (s.waitAt !== undefined ? markWaitReported(wsDir, s.sessionId, s.waitAt) : undefined)),
  );
  return renderWoke(woke.done, woke.stuck, woke.waiting);
}

const wokeCount = (w: { done: SubRow[]; stuck: SubRow[]; waiting: SubRow[] }): number =>
  w.done.length + w.stuck.length + w.waiting.length;

export async function agentCheck(
  wsDir: string,
  callerSessionId: string,
  opts: CheckOptions = {},
): Promise<string> {
  const now = opts.now ?? Date.now;
  const sleep = opts.sleep ?? defaultSleep;

  // 기다리기 전에 먼저 확인한다. 메인이 항상 대기 중인 것은 아니어서 부르기 전에 이미 끝나
  // 있는 서브가 있을 수 있고, 기다리기부터 시작하면 그것을 놓친다(B-6).
  // 기다리지 않는 check는 승인 대기를 매번 그대로 보여 준다. --wait만 같은 대기를 한 번만 깨운다.
  let subs = await listSubs(wsDir, callerSessionId);
  let woke = wakers(subs, opts.wait ? await loadReportedWaitAt(wsDir, subs) : undefined);
  if (wokeCount(woke) > 0) return wakeText(wsDir, woke);
  if (!opts.wait) return renderEmpty(wsDir, subs, false);

  const deadline = now() + (opts.forSec ?? DEFAULT_WAIT_SEC) * 1000;
  while (now() < deadline) {
    await sleep(WAIT_POLL_MS);
    subs = await listSubs(wsDir, callerSessionId);
    woke = wakers(subs, await loadReportedWaitAt(wsDir, subs));
    // 조건이 이뤄지면 즉시 반환한다. 상한은 고정된 대기 시간이 아니라 한 번의 호출이
    // 기다리는 최대 시간이다.
    if (wokeCount(woke) > 0) return wakeText(wsDir, woke);
  }
  return renderEmpty(wsDir, subs, true);
}

// ─── 호스트를 부르는 넷 ──────────────────────────────────────────────────

let requestSeq = 0;

function newRequest(kind: string, payload: unknown): HostRequest {
  requestSeq += 1;
  return { id: `${process.pid}-${Date.now()}-${requestSeq}`, kind, at: Date.now(), payload };
}

async function callHost(sessionDir: string | undefined, kind: string, payload: unknown): Promise<string> {
  if (!sessionDir) {
    return '이 세션의 자리를 알 수 없어 호스트에 요청을 넘기지 못했다.';
  }
  const result = await sendHostRequest(sessionDir, newRequest(kind, payload));
  return result.output;
}

export interface AgentStartOptions {
  models?: Partial<Record<CliKind, string>>;
  efforts?: Partial<Record<CliKind, string>>;
}

export function agentStart(
  sessionDir: string | undefined,
  prompt: string,
  harnesses: string[],
  isolate: boolean,
  opts?: AgentStartOptions,
): Promise<string> {
  const payload: {
    prompt: string;
    harnesses: string[];
    isolate: boolean;
    models?: Partial<Record<CliKind, string>>;
    efforts?: Partial<Record<CliKind, string>>;
  } = { prompt, harnesses, isolate };
  if (opts?.models && Object.keys(opts.models).length > 0) {
    payload.models = opts.models;
  }
  if (opts?.efforts && Object.keys(opts.efforts).length > 0) {
    payload.efforts = opts.efforts;
  }
  return callHost(sessionDir, HOST_AGENT_START, payload);
}

export function agentSend(
  sessionDir: string | undefined,
  name: string,
  prompt: string,
): Promise<string> {
  return callHost(sessionDir, HOST_AGENT_SEND, { name, prompt });
}

export function agentStop(sessionDir: string | undefined, name: string): Promise<string> {
  return callHost(sessionDir, HOST_AGENT_STOP, { name });
}

export function agentClose(sessionDir: string | undefined, name: string): Promise<string> {
  return callHost(sessionDir, HOST_AGENT_CLOSE, { name });
}

// 라운드 정리. 이름을 안 받는다 — 무엇을 남길지는 머지 표시가 정한다(B-7).
export function agentCloseRound(sessionDir: string | undefined): Promise<string> {
  return callHost(sessionDir, HOST_AGENT_CLOSE, { round: true });
}

export function agentMerge(sessionDir: string | undefined, name: string): Promise<string> {
  return callHost(sessionDir, HOST_AGENT_MERGE, { name });
}

// 부모 없는 새 메인 세션 탭. 하니스를 안 주면 호스트가 부른 세션의 하니스로 정한다.
export function sessionNew(sessionDir: string | undefined, harness?: string): Promise<string> {
  return callHost(sessionDir, HOST_SESSION_NEW, harness ? { harness } : {});
}

export function agentModels(
  sessionDir: string | undefined,
  harnesses?: string[],
): Promise<string> {
  return callHost(
    sessionDir,
    HOST_AGENT_MODELS,
    harnesses && harnesses.length > 0 ? { harnesses } : {},
  );
}

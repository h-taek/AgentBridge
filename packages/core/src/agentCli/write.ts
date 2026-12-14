// 에이전트용 CLI의 기억 쓰기 명령 (0.11.0 spec/02 §2).
//
// `memory add`·`update`·`delete`는 승인 없이 바로 반영된다. 쓰는 일은 익스텐션 호스트가 한다 —
// 그래야 쓰는 순간 패널이 갱신되고, 같은 파일을 두 프로세스가 동시에 쓰지 않는다.
//
// 서브 세션은 기억을 쓰지 않는다. 남길 것은 보고에 적고 메인이 판단한다.

import { promises as fsp } from 'node:fs';
import { join } from 'node:path';

import { MEMORY_SCOPES, type MemoryScope } from '../shared/global';
import { HOST_MEMORY_WRITE, sendHostRequest } from '../hostRequest';
import { getGlobalDir } from '../globalPaths';
import {
  addMemoryFile,
  deleteMemoryFile,
  updateMemoryFile,
  type MemoryPatch,
  type MemorySide,
} from '../globalStore';
import {
  MemoryInputError,
  validateMemoryBody,
  validateMemoryDescription,
  validateMemoryInput,
  validateMemoryName,
  validateMemoryType,
} from '../globalValidate';
import { resolveProfileIdForScope } from './read';

export class WriteError extends Error {}

export type MemoryWriteFields = {
  name?: string;
  description?: string;
  type?: string;
  body?: string;
};

export type MemoryWriteRequest = {
  op: 'add' | 'update' | 'delete';
  // 이름 겹침을 보고 이름으로 찾을 모든 자리. add는 이 가운데 `scope` 자리에 쓴다.
  sides: MemorySide[];
  scope?: MemoryScope;
  // update·delete의 대상 이름. add에서는 쓰지 않는다(새 이름은 fields.name).
  target?: string;
  fields: MemoryWriteFields;
};

const SUB_REFUSAL = '서브 세션은 기억을 쓰지 않는다. 보고 끝 \'To remember\'에 적는다';

// 이 세션이 서브인지 (0.9.0 spec/03 §2) — 세션 기록의 parentSessionId. 못 읽으면 메인으로 본다.
export async function isSubSessionCaller(wsDir: string, sessionToken: string): Promise<boolean> {
  if (!sessionToken || sessionToken.includes('/') || sessionToken.includes('\\')) return false;
  try {
    const raw = await fsp.readFile(join(wsDir, 'workspace.json'), 'utf8');
    const sessions = (JSON.parse(raw)?.sessions ?? []) as Array<{ sessionId?: string; parentSessionId?: string }>;
    const mine = sessions.find((s) => s.sessionId === sessionToken);
    return !!mine?.parentSessionId;
  } catch {
    return false;
  }
}

// 이 워크스페이스에서 기억이 설 수 있는 자리. 프로젝트 자리를 못 정하면 전역만이다.
export async function resolveMemorySides(wsDir: string): Promise<MemorySide[]> {
  const sides: MemorySide[] = [];
  for (const scope of MEMORY_SCOPES) {
    const profileId = await resolveProfileIdForScope(wsDir, scope);
    if (profileId) sides.push({ scope, profileId });
  }
  return sides;
}

function optionalString(v: unknown, label: string): string | undefined {
  if (v === undefined || v === null) return undefined;
  if (typeof v !== 'string') throw new WriteError(`${label}은(는) 문자열이다`);
  return v;
}

function parseSides(v: unknown): MemorySide[] {
  if (!Array.isArray(v) || v.length === 0) throw new WriteError('기억 자리가 없다');
  return v.map((s) => {
    const rec = (s ?? {}) as Record<string, unknown>;
    if (!(MEMORY_SCOPES as readonly unknown[]).includes(rec.scope)) throw new WriteError('기억 자리의 모양이 아니다');
    if (typeof rec.profileId !== 'string' || !rec.profileId) throw new WriteError('기억 자리의 모양이 아니다');
    return { scope: rec.scope as MemoryScope, profileId: rec.profileId };
  });
}

// 입력 검사 실패는 모델이 고칠 수 있는 오류라 WriteError로 바꿔 그대로 보인다.
function guard<T>(fn: () => T): T {
  try {
    return fn();
  } catch (e) {
    if (e instanceof MemoryInputError) throw new WriteError(e.message);
    throw e;
  }
}

// 봉투는 다른 프로세스에서 JSON으로 건너온다. 모양을 믿지 않고 확인한다.
// CLI도 보내기 전에 이것을 거친다 — 잘못된 인자는 호스트 왕복 없이 그 자리에서 거절된다.
export function parseMemoryWriteRequest(payload: unknown): MemoryWriteRequest {
  if (!payload || typeof payload !== 'object' || Array.isArray(payload)) {
    throw new WriteError('쓰기 요청의 모양이 아니다');
  }
  const p = payload as Record<string, unknown>;
  if (p.op !== 'add' && p.op !== 'update' && p.op !== 'delete') throw new WriteError('알 수 없는 쓰기 종류다');
  const sides = parseSides(p.sides);
  const raw = (p.fields ?? {}) as Record<string, unknown>;
  if (typeof raw !== 'object' || Array.isArray(raw)) throw new WriteError('필드의 모양이 아니다');
  const fields: MemoryWriteFields = {
    name: optionalString(raw.name, '--name'),
    description: optionalString(raw.description, '--description'),
    type: optionalString(raw.type, '--type'),
    body: optionalString(raw.body, '--body'),
  };

  if (p.op === 'add') {
    if (!(MEMORY_SCOPES as readonly unknown[]).includes(p.scope)) throw new WriteError('--scope는 global 또는 project다');
    const scope = p.scope as MemoryScope;
    if (!sides.some((s) => s.scope === scope)) {
      throw new WriteError('이 워크스페이스의 프로젝트 기억 자리를 찾을 수 없다');
    }
    guard(() => validateMemoryInput(fields));
    return { op: 'add', sides, scope, fields };
  }

  const target = optionalString(p.target, '대상 이름');
  if (!target || !target.trim()) throw new WriteError(`memory ${p.op}에는 기억 이름이 온다`);
  if (p.op === 'update') {
    guard(() => {
      if (fields.name !== undefined) validateMemoryName(fields.name);
      if (fields.description !== undefined) validateMemoryDescription(fields.description);
      if (fields.type !== undefined) validateMemoryType(fields.type);
      if (fields.body !== undefined) validateMemoryBody(fields.body);
    });
    if (Object.values(fields).every((v) => v === undefined)) {
      throw new WriteError('memory update에 바꿀 칸이 없다 (--name, --description, --type, --body)');
    }
  }
  return { op: p.op, sides, target: target.trim(), fields };
}

const SCOPE_LABEL: Record<MemoryScope, string> = { global: '전역', project: '프로젝트' };

// 호스트 쪽. 확인된 봉투를 실제 쓰기로 옮긴다.
export async function applyMemoryWrite(storageRoot: string, req: MemoryWriteRequest): Promise<string> {
  const globalDir = getGlobalDir(storageRoot);
  try {
    if (req.op === 'add') {
      const input = validateMemoryInput(req.fields);
      const side = req.sides.find((s) => s.scope === req.scope)!;
      await addMemoryFile(globalDir, side, input, req.sides);
      return `기억을 썼다 (${input.name}, ${SCOPE_LABEL[side.scope]}).`;
    }
    if (req.op === 'delete') {
      const side = await deleteMemoryFile(globalDir, req.sides, req.target!);
      return `기억을 지웠다 (${req.target}, ${SCOPE_LABEL[side.scope]}).`;
    }
    const patch: MemoryPatch = {
      ...(req.fields.name !== undefined ? { name: req.fields.name } : {}),
      ...(req.fields.description !== undefined ? { description: req.fields.description } : {}),
      ...(req.fields.type !== undefined ? { type: validateMemoryType(req.fields.type) } : {}),
      ...(req.fields.body !== undefined ? { body: req.fields.body } : {}),
    };
    const out = await updateMemoryFile(globalDir, req.sides, req.target!, patch);
    const renamed = out.name !== req.target ? ` → ${out.name}` : '';
    return `기억을 고쳤다 (${req.target}${renamed}, ${SCOPE_LABEL[out.side.scope]}).`;
  } catch (e) {
    if (e instanceof MemoryInputError) throw new WriteError(e.message);
    throw e;
  }
}

// CLI 쪽. 호스트가 없으면 쓰지 않는다 — 여기서 몰래 직접 쓰면 화면과 어긋난 채로 쌓인다.
export async function requestMemoryWrite(
  wsDir: string,
  sessionToken: string,
  sessionDir: string | undefined,
  raw: unknown,
): Promise<string> {
  if (await isSubSessionCaller(wsDir, sessionToken)) throw new WriteError(SUB_REFUSAL);
  const req = parseMemoryWriteRequest(raw);
  if (!sessionDir) {
    throw new WriteError('이 세션의 자리를 알 수 없어 쓰기를 넘기지 못했다. 앱 안에서 부른다.');
  }
  const result = await sendHostRequest(sessionDir, {
    id: `mem-${process.pid}-${Date.now()}`,
    kind: HOST_MEMORY_WRITE,
    at: Date.now(),
    payload: req,
  });
  // 호스트가 거절한 것은 여기서도 실패다. 성공과 같은 종료 코드로 내면 모델이 썼다고 믿는다.
  if (!result.ok) throw new WriteError(result.output);
  return result.output;
}

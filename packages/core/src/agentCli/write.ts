// 에이전트용 CLI의 쓰기 명령들 (0.5.0 3단계 W3).
//
// 장기 기억을 대화 중인 모델이 직접 남긴다. 다만 문서로 바로 가지 않고 제안 큐로 간다 —
// 사람 승인 없이 장기 기억이 늘지 않는다는 성질은 자동 추출에서 이미 지키고 있고, 쓰는
// 주체가 바뀌었다고 풀 이유가 없다(B-5).
//
// 중복은 규칙으로 막는다. 유사도 판정을 얹지 않고, "쓰려면 먼저 전부 읽는다. 없으면 add,
// 있으면 update"를 스킬에 싣는다. 그 시점의 모델은 전체 지식과 전체 대화를 함께 들고 있다.

import { GLOBAL_CATEGORIES, type GlobalCategory, type ProposalScope } from '../shared/global';
import { HOST_MEMORY_WRITE, sendHostRequest } from '../hostRequest';
import { getGlobalDir } from '../globalPaths';
import { readProfileDocs } from '../globalStore';
import { discardProposal, readProposals, writeProposals } from '../proposalStore';
import type { SearchDocRecord } from '../globalSearch';
import { resolveProfileIdForScope } from './read';

export type MemoryWriteFields = {
  title?: string;
  summary?: string;
  body?: string;
};

export class WriteError extends Error {}

function assertCategory(v: string | undefined): GlobalCategory {
  if (!v || !(GLOBAL_CATEGORIES as readonly string[]).includes(v)) {
    throw new WriteError(`--category는 다음 중 하나다: ${GLOBAL_CATEGORIES.join(', ')}`);
  }
  return v as GlobalCategory;
}

// 모델이 쓴 것은 추측이 아니라 단언이다. 자동 추출의 확신도와 같은 자리를 쓰되 값은 최대다.
const MODEL_WRITE_CONFIDENCE = 1;

function assertFilled(fields: MemoryWriteFields): void {
  for (const [name, v] of [
    ['--title', fields.title],
    ['--summary', fields.summary],
    ['--body', fields.body],
  ] as const) {
    if (!v || !v.trim()) throw new WriteError(`${name}이(가) 비어 있다`);
  }
}

export async function addMemory(
  storageRoot: string,
  profileId: string,
  scope: ProposalScope,
  category: string | undefined,
  fields: MemoryWriteFields,
): Promise<string> {
  const cat = assertCategory(category);
  assertFilled(fields);

  const globalDir = getGlobalDir(storageRoot);
  const docs = await readProfileDocs(globalDir, profileId, scope).catch(() => []);
  const { written, skipped } = await writeProposals(
    globalDir,
    profileId,
    [{
      category: cat,
      scope,
      title: fields.title!.trim(),
      summary: fields.summary!.trim(),
      body: fields.body!.trim(),
      confidence: MODEL_WRITE_CONFIDENCE,
    }],
    { existingDocTitles: docs.map((d) => ({ category: d.category, title: d.title })) },
    scope,
  );

  if (skipped.length > 0) {
    const hit = skipped[0]!;
    if (hit.reason === 'pending') {
      const pid = hit.pendingId ?? '<id>';
      return `대기열에 같은 제목의 제안이 있다 (${pid}). 바꾸려면 memory withdraw ${pid} 뒤에 다시 add 한다`;
    }
    return '같은 제목이 이미 있다. 고치려면 memory update <식별자>를 쓴다.';
  }
  return `제안 큐에 넣었다 (${written[0]!.id}). 사용자가 승인해야 지식이 된다.`;
}

// 식별자는 읽기 출력에 실린 `<카테고리>/<slug>`다. 새 체계를 만들지 않고 문서 자리를 그대로 쓴다.
function parseDocId(id: string): { category: string; slug: string } {
  const i = id.indexOf('/');
  if (i <= 0 || i === id.length - 1) {
    throw new WriteError('식별자는 <카테고리>/<slug> 형식이다. memory user로 목록을 본다');
  }
  return { category: id.slice(0, i), slug: id.slice(i + 1) };
}

export async function updateMemory(
  storageRoot: string,
  profileId: string,
  scope: ProposalScope,
  id: string,
  fields: MemoryWriteFields,
): Promise<string> {
  const { category, slug } = parseDocId(id);
  const globalDir = getGlobalDir(storageRoot);
  const docs = await readProfileDocs(globalDir, profileId, scope).catch(() => []);
  const target: SearchDocRecord | undefined = docs.find(
    (d) => d.category === category && d.slug === slug,
  );
  if (!target) throw new WriteError(`${id}에 해당하는 항목이 없다. memory user로 목록을 본다`);

  // memory read는 승인된 본문만 읽는다. 같은 항목을 고치는 제안이 이미 대기 중일 때 또 쓰면
  // 앞 제안의 내용을 지우므로, 대기 중인 제안의 본문을 함께 보여 주고 합쳐 다시 올리게 한다.
  const pendingProposals = await readProposals(globalDir, profileId, scope).catch(() => []);
  const pending = pendingProposals.find(
    (p) => p.category === target.category && p.targetSlug === target.slug,
  );
  if (pending) {
    throw new WriteError(
      [
        `대기 중인 제안이 있다: ${pending.id}`,
        '',
        `제목: ${pending.title}`,
        `요약: ${pending.summary}`,
        '',
        pending.body,
        '',
        `이 본문에 새 내용을 합친 뒤 memory withdraw ${pending.id}로 지우고 다시 올린다.`,
      ].join('\n'),
    );
  }

  // 안 준 필드는 원래 값을 잇는다. 한 줄만 고치려고 전문을 다시 쓰게 하면 그 과정에서
  // 나머지가 바뀐다.
  const { written } = await writeProposals(
    globalDir,
    profileId,
    [{
      category: target.category as GlobalCategory,
      scope,
      title: (fields.title ?? target.title).trim(),
      summary: (fields.summary ?? target.summary).trim(),
      body: (fields.body ?? target.body).trim(),
      confidence: MODEL_WRITE_CONFIDENCE,
      ...(target.indexEntries.length ? { indexEntries: target.indexEntries } : {}),
      targetSlug: target.slug,
    }],
    { existingDocTitles: [] },
    scope,
  );

  return `고침 제안을 큐에 넣었다 (${written[0]!.id} → ${id}). 사용자가 승인해야 반영된다.`;
}

const SCOPE_LABEL: Record<ProposalScope, string> = { user: '사용자 지식', project: '프로젝트 지식' };

export type ScopedTarget = { scope: ProposalScope; profileId: string };

function assertProposalId(id: string): void {
  if (!id || !id.trim()) throw new WriteError('내릴 제안의 식별자가 없다');
  if (id.includes('/') || id.includes('\\') || id === '.' || id === '..') {
    throw new WriteError('제안 식별자 형식이 아니다. memory pending으로 확인한다');
  }
}

// 양쪽 또는 지정한 쪽에서 대상의 존재를 확인해 범위와 프로필을 정한다.
async function resolveScopedTarget(
  wsDir: string,
  scope: ProposalScope | undefined,
  existsInScope: (scope: ProposalScope, profileId: string) => Promise<boolean>,
  notFoundMsg: string,
): Promise<ScopedTarget> {
  const scopes: ProposalScope[] = scope ? [scope] : ['user', 'project'];
  const found: ScopedTarget[] = [];
  for (const s of scopes) {
    const profileId = await resolveProfileIdForScope(wsDir, s);
    if (!profileId) {
      if (scope) throw new WriteError('이 워크스페이스의 프로젝트 지식 자리를 찾을 수 없다');
      continue;
    }
    if (await existsInScope(s, profileId)) {
      found.push({ scope: s, profileId });
    }
  }
  if (found.length === 0) throw new WriteError(notFoundMsg);
  if (found.length > 1) throw new WriteError('양쪽에 같은 식별자가 있다. --scope로 고른다');
  return found[0]!;
}

// `memory update`가 고칠 문서의 범위와 프로필을 찾는다.
export async function resolveUpdateTarget(
  storageRoot: string,
  wsDir: string,
  id: string,
  scope?: ProposalScope,
): Promise<ScopedTarget> {
  const { category, slug } = parseDocId(id);
  const globalDir = getGlobalDir(storageRoot);
  return resolveScopedTarget(
    wsDir,
    scope,
    async (s, profileId) => {
      const docs = await readProfileDocs(globalDir, profileId, s).catch(() => []);
      return docs.some((d) => d.category === category && d.slug === slug);
    },
    `${id}에 해당하는 항목이 없다. memory user로 목록을 본다`,
  );
}

// `memory pending` — 대기 중인 제안을 쪽별로 읽는다. CLI만으로 끝난다.
export async function listPendingProposals(
  storageRoot: string,
  wsDir: string,
  scope?: ProposalScope,
): Promise<string> {
  const globalDir = getGlobalDir(storageRoot);
  const scopes: ProposalScope[] = scope ? [scope] : ['user', 'project'];
  const lines: string[] = [];

  for (const s of scopes) {
    const profileId = await resolveProfileIdForScope(wsDir, s);
    if (!profileId) continue;
    const proposals = await readProposals(globalDir, profileId, s).catch(() => []);
    if (proposals.length === 0) continue;
    lines.push(`### ${SCOPE_LABEL[s]}`);
    for (const p of proposals) {
      const kind = p.targetSlug ? `고침 ${p.category}/${p.targetSlug}` : '새 항목';
      lines.push(`${p.id}  ${kind}  ${p.title}`);
    }
    lines.push('');
  }

  if (lines.length === 0) return '대기 중인 제안이 없다';
  return lines.join('\n').trimEnd();
}

// `memory withdraw`가 내릴 대기 제안의 범위와 프로필을 찾는다.
export async function resolveWithdrawTarget(
  storageRoot: string,
  wsDir: string,
  id: string,
  scope?: ProposalScope,
): Promise<ScopedTarget> {
  assertProposalId(id);
  const globalDir = getGlobalDir(storageRoot);
  return resolveScopedTarget(
    wsDir,
    scope,
    async (s, profileId) => {
      const proposals = await readProposals(globalDir, profileId, s).catch(() => []);
      return proposals.some((p) => p.id === id);
    },
    `${id}에 해당하는 대기 제안이 없다. memory pending으로 목록을 본다`,
  );
}

export async function withdrawMemory(
  storageRoot: string,
  profileId: string,
  scope: ProposalScope,
  id: string,
): Promise<string> {
  assertProposalId(id);
  const removed = await discardProposal(getGlobalDir(storageRoot), profileId, id, scope);
  if (!removed) {
    throw new WriteError(`${id}에 해당하는 대기 제안이 없다. memory pending으로 목록을 본다`);
  }
  return `대기 제안을 내렸다 (${id}).`;
}

// ─── 호스트를 거치는 쓰기 ────────────────────────────────────────────────
//
// 쓰는 일 자체는 CLI가 할 수 있다. 그런데 그렇게 쓰면 화면이 그 사실을 모른다 — 제안 뱃지도
// 목록도 익스텐션이 들고 있고, 그쪽에서 다시 읽는 계기는 패널을 여는 것뿐이다. 쓰는 주체를
// 화면을 쥔 쪽으로 옮기면 쓰는 순간이 곧 갱신하는 순간이 된다.
//
// 겸사겸사 덮어쓰기 경합도 사라진다. 승인과 버림이 같은 파일을 다시 쓰는데, 그 둘도 익스텐션의
// 일이라 이제 한 프로세스 안에서 차례로 일어난다. (`agent merge`가 workspace.json 때문에
// 호스트를 거치는 것과 같은 이유의 다른 축이다.)

export type MemoryWriteRequest = {
  op: 'add' | 'update' | 'withdraw';
  scope: ProposalScope;
  profileId: string;
  category?: string;
  // op가 update일 때의 대상(`<카테고리>/<slug>`) 또는 withdraw일 때의 제안 id.
  id?: string;
  fields: MemoryWriteFields;
};

function optionalString(v: unknown, label: string): string | undefined {
  if (v === undefined || v === null) return undefined;
  if (typeof v !== 'string') throw new WriteError(`${label}은(는) 문자열이다`);
  return v;
}

// 봉투는 다른 프로세스에서 JSON으로 건너온다. 모양을 믿지 않고 확인한다.
//
// CLI도 보내기 전에 이것을 거친다. 잘못된 인자는 왕복 없이 그 자리에서 거절돼야 한다 —
// 호스트까지 갔다 와서 알려주면 모델은 10초를 기다린 뒤에야 오타를 안다.
export function parseMemoryWriteRequest(payload: unknown): MemoryWriteRequest {
  if (!payload || typeof payload !== 'object' || Array.isArray(payload)) {
    throw new WriteError('쓰기 요청의 모양이 아니다');
  }
  const p = payload as Record<string, unknown>;
  if (p.op !== 'add' && p.op !== 'update' && p.op !== 'withdraw') {
    throw new WriteError(`알 수 없는 쓰기 종류다`);
  }
  if (p.scope !== 'user' && p.scope !== 'project') throw new WriteError('--scope는 user 또는 project다');
  if (typeof p.profileId !== 'string' || !p.profileId) throw new WriteError('프로필 자리가 없다');
  const id = optionalString(p.id, 'id');
  if (p.op === 'update') {
    if (!id) throw new WriteError('고칠 항목의 식별자가 없다');
    parseDocId(id); // 형식이 아니면 여기서 거절한다
  }
  if (p.op === 'withdraw') {
    assertProposalId(id ?? '');
  }
  const rawFields = (p.fields ?? {}) as Record<string, unknown>;
  if (typeof rawFields !== 'object' || Array.isArray(rawFields)) throw new WriteError('필드의 모양이 아니다');
  const fields: MemoryWriteFields = {
    title: optionalString(rawFields.title, '--title'),
    summary: optionalString(rawFields.summary, '--summary'),
    body: optionalString(rawFields.body, '--body'),
  };
  // 새로 쓰는 것은 셋이 다 있어야 한다. 고치는 것은 안 준 필드를 원래 값으로 잇는다.
  let category: string | undefined = optionalString(p.category, '--category');
  if (p.op === 'add') {
    category = assertCategory(category);
    assertFilled(fields);
  }
  return { op: p.op, scope: p.scope, profileId: p.profileId, category, id, fields };
}

// 호스트 쪽. 확인된 봉투를 실제 쓰기로 옮긴다.
export function applyMemoryWrite(storageRoot: string, req: MemoryWriteRequest): Promise<string> {
  if (req.op === 'add') {
    return addMemory(storageRoot, req.profileId, req.scope, req.category, req.fields);
  }
  if (req.op === 'withdraw') {
    return withdrawMemory(storageRoot, req.profileId, req.scope, req.id!);
  }
  return updateMemory(storageRoot, req.profileId, req.scope, req.id!, req.fields);
}

// CLI 쪽. 호스트가 없으면 쓰지 않는다 — 여기서 몰래 직접 쓰면 화면과 어긋난 채로 쌓인다.
export async function requestMemoryWrite(
  sessionDir: string | undefined,
  raw: unknown,
): Promise<string> {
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

// 에이전트용 CLI의 읽기 명령들 (0.5.0 3단계 W2).
//
// 맥락이 pull로 바뀌면서(B-4) 모델이 필요한 것만 골라 가져간다. 그래서 도구가 잘게 나뉜다 —
// 읽기 도구가 하나뿐이면 부를 때 뭉텅이가 돌아오고, 도구 결과도 대화에 쌓이므로 예산 문제가
// 자리만 옮긴다.
//
// 출력은 사람이 읽는 텍스트다. 소비자가 모델이라 그대로 맥락에 들어가는 편이 낫다(B-5).
// 지식 항목에는 식별자가 함께 실린다 — `memory update`가 무엇을 고칠지 지목해야 하기 때문이다.

import { promises as fsp } from 'fs';
import { join } from 'path';
import { MEMORY_SCOPES, type MemoryScope } from '../shared/global';
import type { MemoryRecord, MemorySide } from '../globalStore';
import { readIR } from '../irStore';
import { readAllTurns, readTurnHistory } from '../turnsStore';
import { findMemory, readMemories, resolveProfile } from '../globalStore';
import { getGlobalDir } from '../globalPaths';
import { resolveProjectProfileId } from '../gitRemote';
import { appendMemoryReadLog } from '../memoryReadLog';
import { renderIrSections } from './irRender';

// ─── context ────────────────────────────────────────────────────────────

// IR은 턴이 몇 개 쌓일 때마다 오래된 쪽을 흡수하므로 늘 최근 몇 턴이 빠져 있다. 그 턴들은
// 아직 turns.jsonl에 있다. 경계를 적지 않으면 모델이 IR을 낡은 것으로 오해하고 엉뚱한 범위를
// 읽으러 가므로, 빠진 턴 수와 그걸 읽는 명령을 머리에 싣는다.
export async function readContext(wsDir: string): Promise<string> {
  const ir = await readIR(wsDir);
  if (!ir) return '저장된 작업 상태가 없다. 아직 압축된 맥락이 쌓이지 않았다.';
  const pending = (await readAllTurns(wsDir)).length;
  const boundary =
    pending > 0
      ? `${ir.meta.updatedAt}까지의 대화를 압축한 상태다. 그 뒤 ${pending}턴은 아직 여기 없다 — \`turns --last ${pending}\`로 원문을 본다.`
      : `${ir.meta.updatedAt}까지의 대화를 압축한 상태다. 그 뒤 쌓인 턴은 없다.`;
  return `## 작업 상태 (압축된 맥락)\n\n${boundary}\n\n${renderIrSections(ir)}`;
}

// ─── turns ──────────────────────────────────────────────────────────────

export async function readTurns(wsDir: string, lastN: number): Promise<string> {
  const all = await readTurnHistory(wsDir);
  if (all.length === 0) return '기록된 턴이 없다.';
  const turns = all.slice(-lastN);
  const lines = [`## 최근 대화 원문 (${turns.length}턴, 오래된 것부터)`, ''];
  for (const t of turns) {
    lines.push(`[${t.model || '?'} · ${t.completedAt || ''}]`);
    lines.push(`user: ${t.user || ''}`);
    lines.push(`assistant: ${t.assistantBody || ''}`);
    if (Array.isArray(t.toolCalls) && t.toolCalls.length > 0) {
      lines.push('tools:');
      for (const c of t.toolCalls) lines.push(`  - ${c.tool || '?'}(${c.arg || ''})`);
    }
    lines.push('');
  }
  return lines.join('\n').trimEnd();
}

// ─── memory (0.11.0 spec/02 §2) ─────────────────────────────────────────

// 프로젝트 기억의 키는 정규화한 git remote다(없으면 폴더 경로). 워크스페이스 폴더는
// workspace.json이 안다 — CLI가 도는 셸의 cwd로 정하지 않는다. 에이전트가 하위 폴더로
// 옮겨 앉거나 worktree에서 도는 경우에 값이 달라지기 때문이다.
export async function resolveProfileIdForScope(
  wsDir: string,
  scope: MemoryScope,
): Promise<string | null> {
  return scope === 'project' ? resolveProjectId(wsDir) : resolveProfile(basenameOf(wsDir));
}

async function resolveProjectId(wsDir: string): Promise<string | null> {
  try {
    const raw = await fsp.readFile(join(wsDir, 'workspace.json'), 'utf8');
    const workspacePath = JSON.parse(raw)?.workspacePath;
    if (typeof workspacePath !== 'string' || !workspacePath) return null;
    return await resolveProjectProfileId(workspacePath);
  } catch {
    return null;
  }
}

function basenameOf(p: string): string {
  const parts = p.split(/[\\/]/).filter(Boolean);
  return parts[parts.length - 1] ?? p;
}

const SCOPE_LABEL: Record<MemoryScope, string> = { global: '전역', project: '프로젝트' };

function renderList(docs: MemoryRecord[], full: boolean): string {
  const lines: string[] = [];
  for (const d of docs) {
    lines.push(`- ${d.name} — ${d.description}`);
    lines.push(`  ${d.type}${d.pinned ? ' · pinned' : ''}`);
    if (full && d.body) lines.push(`  ${d.body.split('\n').join('\n  ')}`);
  }
  return lines.join('\n');
}

// `memory global`·`memory project [--full]`.
export async function readMemory(
  storageRoot: string,
  wsDir: string,
  scope: MemoryScope,
  full: boolean,
): Promise<string> {
  const globalDir = getGlobalDir(storageRoot);
  const profileId = await resolveProfileIdForScope(wsDir, scope);
  if (!profileId) return '이 워크스페이스의 프로젝트 기억 자리를 찾을 수 없다.';

  const docs = await readMemories(globalDir, profileId, scope).catch(() => []);
  if (docs.length === 0) return `${SCOPE_LABEL[scope]} 기억이 아직 없다.`;

  const head = full
    ? `## ${SCOPE_LABEL[scope]} 기억 (${docs.length}건, 전문)`
    : `## ${SCOPE_LABEL[scope]} 기억 (${docs.length}건, 요약)\n\n줄 앞의 값이 이름이다. 전문은 --full로 본다.`;
  return `${head}\n\n${renderList(docs, full)}`;
}

// `memory read <name>`. 이름은 두 자리를 통틀어 하나라 자리를 가리지 않고 찾는다.
export async function readMemoryDoc(storageRoot: string, wsDir: string, name: string): Promise<string> {
  const globalDir = getGlobalDir(storageRoot);
  const sides: MemorySide[] = [];
  for (const scope of MEMORY_SCOPES) {
    const profileId = await resolveProfileIdForScope(wsDir, scope);
    if (profileId) sides.push({ scope, profileId });
  }
  const hit = await findMemory(globalDir, sides, String(name || '').trim());
  if (!hit) return `"${name}"에 해당하는 기억이 없다. 이름은 기억 목차 줄 앞에 있다.`;

  await appendMemoryReadLog(globalDir, [{ id: hit.record.name, scope: hit.side.scope }]);
  const r = hit.record;
  const lines = [
    `## ${r.name} (${hit.side.scope} · ${r.type}${r.pinned ? ' · pinned' : ''})`,
    r.description,
    '',
    r.body,
  ];
  return lines.join('\n').trimEnd();
}

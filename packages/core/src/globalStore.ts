// 장기 기억 저장소 (0.11.0 spec/02 §1~§2).
// 락 규율: 쓰기(ensureProfile, add/update/delete, 고정 토글)는 각자 withFileLock(globalDir)를 잡는다.
import { promises as fsp } from 'node:fs';
import { isAbsolute, join, relative, resolve } from 'node:path';

import { withFileLock } from './fileLock';
import { DEFAULT_PROFILE_ID, profileDir, profilesRoot, projectsRoot, profileDocsDir, profileIndexPath } from './globalPaths';
import { parseMemoryFile, renderMemoryFile, renderMemoryIndex } from './globalMarkdown';
import { MemoryInputError, validateMemoryBody, validateMemoryDescription, validateMemoryName } from './globalValidate';
import type { MemoryInput, MemoryScope, MemoryType } from './shared/global';

// 기억 파일 하나를 읽은 레코드.
export type MemoryRecord = {
  name: string;
  description: string;
  type: MemoryType;
  pinned: boolean;
  body: string;
  path: string;
};

// 기억이 서는 한 자리 — 자리 종류와 그 폴더의 프로필 id.
export type MemorySide = { scope: MemoryScope; profileId: string };

// 전역 프로필은 계속 하나다(default). 프로젝트 프로필은 git remote로 정해지므로
// 워크스페이스 id가 아니라 폴더 경로가 필요하다 — resolveProjectProfileId(gitRemote.ts)가 맡는다.
export function resolveProfile(_workspaceId: string): string {
  return DEFAULT_PROFILE_ID;
}

// 프로필 골격을 만든다. 이미 있으면 무손상 반환(멱등).
// tmp 디렉토리에 완성 후 atomic rename publish — 반쯤 만들어진 프로필을 읽는 일 방지.
export async function ensureProfile(
  globalDir: string,
  profileId: string,
  scope: MemoryScope = 'global',
): Promise<void> {
  await withFileLock(globalDir, async () => {
    const dir = profileDir(globalDir, profileId, scope); // 단일 세그먼트 검증 포함
    try {
      await fsp.stat(dir);
      return; // 이미 존재
    } catch {
      /* 없음 → 생성 */
    }
    const root = scope === 'project' ? projectsRoot(globalDir) : profilesRoot(globalDir);
    await fsp.mkdir(root, { recursive: true });
    const tmp = join(root, `.tmp-${profileId}-${process.pid}-${Date.now()}`);
    await fsp.rm(tmp, { recursive: true, force: true });
    await fsp.mkdir(join(tmp, 'docs'), { recursive: true });
    const now = new Date().toISOString();
    await fsp.writeFile(
      join(tmp, 'profile.json'),
      JSON.stringify({ version: 1, name: profileId, summary: '', createdAt: now, updatedAt: now }, null, 2) + '\n',
      'utf8',
    );
    try {
      await fsp.rename(tmp, dir);
    } catch {
      // 경합 패자(이미 누군가 publish) 또는 부분 실패 — tmp 정리
      await fsp.rm(tmp, { recursive: true, force: true });
    }
  });
}

export function ensureDefaultProfile(globalDir: string): Promise<void> {
  return ensureProfile(globalDir, DEFAULT_PROFILE_ID);
}

// docs/ 바로 아래 .md만 기억이다. 머리가 없는 파일(옛 형식 등)은 읽지 않는다.
export async function readMemories(
  globalDir: string,
  profileId: string,
  scope: MemoryScope = 'global',
): Promise<MemoryRecord[]> {
  const docsDir = profileDocsDir(globalDir, profileId, scope);
  const entries = await fsp.readdir(docsDir, { withFileTypes: true }).catch(() => []);
  const recs: MemoryRecord[] = [];
  for (const entry of entries) {
    if (!entry.isFile() || !entry.name.endsWith('.md')) continue;
    const path = join(docsDir, entry.name);
    const parsed = parseMemoryFile(await fsp.readFile(path, 'utf8').catch(() => ''));
    if (!parsed) continue;
    recs.push({ ...parsed, path });
  }
  return recs.sort((a, b) => a.name.localeCompare(b.name));
}

// 목차를 기억 파일에 맞춘다 (spec/02 §1.4). 폴더가 없으면 아무것도 만들지 않고 null.
// 내용이 같으면 쓰지 않는다. tmp → rename이라 읽는 쪽이 반쯤 쓴 파일을 보지 않는다.
export async function syncProfileIndex(
  globalDir: string,
  profileId: string,
  scope: MemoryScope = 'global',
): Promise<string | null> {
  const dir = profileDir(globalDir, profileId, scope);
  const stat = await fsp.stat(dir).catch(() => null);
  if (!stat?.isDirectory()) return null;
  const indexPath = profileIndexPath(globalDir, profileId, scope);
  const next = renderMemoryIndex({ scope, docs: await readMemories(globalDir, profileId, scope) });
  const prev = await fsp.readFile(indexPath, 'utf8').catch(() => null);
  if (prev !== next) {
    const tmp = `${indexPath}.${process.pid}.${Date.now()}.tmp`;
    await fsp.writeFile(tmp, next, 'utf8');
    await fsp.rename(tmp, indexPath);
  }
  return indexPath;
}

// 이름으로 기억을 찾는다. 이름은 두 자리를 통틀어 하나라 많아야 한 건이다.
export async function findMemory(
  globalDir: string,
  sides: MemorySide[],
  name: string,
): Promise<{ side: MemorySide; record: MemoryRecord } | null> {
  for (const side of sides) {
    const recs = await readMemories(globalDir, side.profileId, side.scope).catch(() => []);
    const hit = recs.find((r) => r.name === name);
    if (hit) return { side, record: hit };
  }
  return null;
}

async function assertNameFree(globalDir: string, sides: MemorySide[], name: string): Promise<void> {
  const hit = await findMemory(globalDir, sides, name);
  if (hit) {
    throw new MemoryInputError(
      `"${name}"은(는) 이미 ${hit.side.scope === 'global' ? '전역' : '프로젝트'} 기억에 있다. 고치려면 memory update를 쓴다`,
    );
  }
}

async function writeFileAtomic(path: string, content: string): Promise<void> {
  const tmp = `${path}.${process.pid}.${Date.now()}.tmp`;
  await fsp.writeFile(tmp, content, 'utf8');
  await fsp.rename(tmp, path);
}

// 새 기억을 쓴다. `sides`는 이름 겹침을 볼 모든 자리다(쓰는 자리 포함).
export async function addMemoryFile(
  globalDir: string,
  side: MemorySide,
  input: MemoryInput,
  sides: MemorySide[],
): Promise<string> {
  await ensureProfile(globalDir, side.profileId, side.scope);
  const path = await withFileLock(globalDir, async () => {
    await assertNameFree(globalDir, sides, input.name);
    const docsDir = profileDocsDir(globalDir, side.profileId, side.scope);
    await fsp.mkdir(docsDir, { recursive: true });
    const target = join(docsDir, `${input.name}.md`);
    await writeFileAtomic(target, renderMemoryFile({ ...input, pinned: false }));
    return target;
  });
  await syncProfileIndex(globalDir, side.profileId, side.scope);
  return path;
}

export type MemoryPatch = Partial<MemoryInput>;

// 준 칸만 바꾼다. 이름을 바꾸면 파일 이름도 바꾼다. 고정 표시는 그대로 잇는다.
export async function updateMemoryFile(
  globalDir: string,
  sides: MemorySide[],
  name: string,
  patch: MemoryPatch,
): Promise<{ side: MemorySide; name: string }> {
  const result = await withFileLock(globalDir, async () => {
    const hit = await findMemory(globalDir, sides, name);
    if (!hit) throw new MemoryInputError(`"${name}"에 해당하는 기억이 없다`);
    const next = {
      name: patch.name !== undefined ? validateMemoryName(patch.name) : hit.record.name,
      description:
        patch.description !== undefined ? validateMemoryDescription(patch.description) : hit.record.description,
      type: patch.type ?? hit.record.type,
      body: patch.body !== undefined ? validateMemoryBody(patch.body) : hit.record.body,
      pinned: hit.record.pinned,
    };
    if (next.name !== hit.record.name) await assertNameFree(globalDir, sides, next.name);
    const docsDir = profileDocsDir(globalDir, hit.side.profileId, hit.side.scope);
    const target = join(docsDir, `${next.name}.md`);
    await writeFileAtomic(target, renderMemoryFile(next));
    if (resolve(target) !== resolve(hit.record.path)) await fsp.rm(hit.record.path, { force: true });
    return { side: hit.side, name: next.name };
  });
  await syncProfileIndex(globalDir, result.side.profileId, result.side.scope);
  return result;
}

export async function deleteMemoryFile(
  globalDir: string,
  sides: MemorySide[],
  name: string,
): Promise<MemorySide> {
  const side = await withFileLock(globalDir, async () => {
    const hit = await findMemory(globalDir, sides, name);
    if (!hit) throw new MemoryInputError(`"${name}"에 해당하는 기억이 없다`);
    await fsp.rm(hit.record.path, { force: true });
    return hit.side;
  });
  await syncProfileIndex(globalDir, side.profileId, side.scope);
  return side;
}

// 패널의 고정 토글. 머리의 `pinned`만 바꾸고 목차를 다시 만든다.
export async function setDocPinned(
  globalDir: string,
  profileId: string,
  scope: MemoryScope,
  docPath: string,
  pinned: boolean,
): Promise<void> {
  const docsDir = resolve(profileDocsDir(globalDir, profileId, scope));
  const target = resolve(docPath);
  const rel = relative(docsDir, target);
  if (!rel || rel.startsWith('..') || isAbsolute(rel) || rel.includes('/') || !target.endsWith('.md')) {
    throw new Error(`Invalid docPath "${docPath}": must be a .md file inside profile docs.`);
  }
  await withFileLock(globalDir, async () => {
    const raw = await fsp.readFile(target, 'utf8');
    const parsed = parseMemoryFile(raw);
    if (!parsed) throw new Error(`Not a memory file: ${docPath}`);
    if (parsed.pinned === pinned) return;
    await writeFileAtomic(target, renderMemoryFile({ ...parsed, pinned }));
  });
  await syncProfileIndex(globalDir, profileId, scope);
}

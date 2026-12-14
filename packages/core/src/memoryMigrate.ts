// 옛 형식 기억을 새 형식으로 옮긴다 (0.11.0 spec/02 §6).
//
// 형식만 바꾸고 내용은 고치지 않는다. 설명을 한 줄로 다시 쓰고 본문을 Why/How to apply로 다듬는
// 일은 정리 스킬 몫이다. 옛 형식은 `# 제목 / ## Summary / [## Tags] / [## Index Entries] /
// ## Details`이고 `docs/<분류>/<슬러그>.md`에 있었다.
import { promises as fsp } from 'node:fs';
import { join } from 'node:path';

import { memoryBackupsRoot, profileDir, profileDocsDir, profilesRoot, projectsRoot } from './globalPaths';
import { parseMemoryFile, renderMemoryFile } from './globalMarkdown';
import { syncProfileIndex } from './globalStore';
import { MEMORY_CAPS, type MemoryScope, type MemoryType } from './shared/global';

// 분류 → 유형 기본 대응. 잘못 붙은 것은 정리 스킬이 고친다.
const TYPE_OF_CATEGORY: Record<string, MemoryType> = {
  role: 'user',
  workflows: 'feedback',
  conventions: 'feedback',
  verification: 'feedback',
  repos: 'project',
  domain: 'project',
  general: 'project',
  infra: 'reference',
};

type Side = { scope: MemoryScope; profileId: string };
type LegacyFile = { side: Side; path: string; category: string; slug: string; raw: string };

function isLegacyMemoryFile(raw: string): boolean {
  return parseMemoryFile(raw) === null && /^## Summary\s*$/m.test(raw);
}

function sectionOf(raw: string, heading: string): string {
  const lines = raw.split(/\r?\n/);
  const start = lines.findIndex((l) => l.trim() === `## ${heading}`);
  if (start < 0) return '';
  const out: string[] = [];
  for (let i = start + 1; i < lines.length; i++) {
    // 본문(Details)은 끝까지다 — 본문 안의 `## ` 제목을 절 끝으로 보지 않는다.
    if (heading !== 'Details' && /^## /.test(lines[i]!)) break;
    out.push(lines[i]!);
  }
  return out.join('\n').trim();
}

function legacyPinned(raw: string): boolean {
  const details = raw.search(/^## Details\s*$/m);
  const head = details >= 0 ? raw.slice(0, details) : raw;
  return sectionOf(head, 'Tags')
    .split(/\r?\n/)
    .some((l) => l.trim() === '- pinned');
}

async function listSides(globalDir: string): Promise<Side[]> {
  const sides: Side[] = [];
  for (const [scope, root] of [
    ['global', profilesRoot(globalDir)],
    ['project', projectsRoot(globalDir)],
  ] as const) {
    const entries = await fsp.readdir(root, { withFileTypes: true }).catch(() => []);
    for (const e of entries) {
      if (e.isDirectory() && !e.name.startsWith('.')) sides.push({ scope, profileId: e.name });
    }
  }
  return sides;
}

async function listMd(dir: string, prefix = ''): Promise<string[]> {
  const entries = await fsp.readdir(dir, { withFileTypes: true }).catch(() => []);
  const out: string[] = [];
  for (const e of entries) {
    const rel = prefix ? `${prefix}/${e.name}` : e.name;
    if (e.isDirectory()) out.push(...(await listMd(join(dir, e.name), rel)));
    else if (e.isFile() && e.name.endsWith('.md')) out.push(rel);
  }
  return out.sort();
}

async function findLegacy(globalDir: string, sides: Side[]): Promise<LegacyFile[]> {
  const found: LegacyFile[] = [];
  for (const side of sides) {
    const docsDir = profileDocsDir(globalDir, side.profileId, side.scope);
    for (const rel of await listMd(docsDir)) {
      const path = join(docsDir, rel);
      const raw = await fsp.readFile(path, 'utf8').catch(() => '');
      if (!isLegacyMemoryFile(raw)) continue;
      const parts = rel.replace(/\.md$/, '').split('/');
      const category = parts.length > 1 ? parts[0]! : 'general';
      found.push({ side, path, category, slug: parts[parts.length - 1]!, raw });
    }
  }
  return found;
}

function sanitizeName(s: string): string {
  const v = s
    .toLowerCase()
    .replace(/[^\p{Ll}\p{Lo}\p{N}]+/gu, '-')
    .replace(/-+/g, '-')
    .replace(/^-|-$/g, '');
  return v || 'memory';
}

function clip(s: string, max: number): string {
  return s.length > max ? s.slice(0, max).replace(/-+$/, '') : s;
}

// 끝의 `-<해시 7자>`를 뗀 것이 이름이다. 겹치면 해시를 남긴다. 해시는 32비트 값의 36진수 7자라
// 첫 글자가 늘 0이나 1이다 — 그래서 `-capture` 같은 7자 낱말은 해시로 보지 않는다.
function pickName(slug: string, taken: Set<string>): string {
  const hashMatch = slug.match(/-([01][0-9a-z]{6})$/);
  const hash = hashMatch?.[1] ?? '';
  const base = clip(sanitizeName(hashMatch ? slug.slice(0, -8) : slug), MEMORY_CAPS.name);
  if (!taken.has(base)) return base;
  const suffix = hash || 'dup';
  const withHash = `${clip(base, MEMORY_CAPS.name - suffix.length - 1)}-${suffix}`;
  if (!taken.has(withHash)) return withHash;
  for (let n = 2; ; n++) {
    const v = `${clip(base, MEMORY_CAPS.name - String(n).length - 1)}-${n}`;
    if (!taken.has(v)) return v;
  }
}

function stamp(d = new Date()): string {
  const p = (n: number) => String(n).padStart(2, '0');
  return `${d.getFullYear()}${p(d.getMonth() + 1)}${p(d.getDate())}-${p(d.getHours())}${p(d.getMinutes())}${p(d.getSeconds())}`;
}

export type MigrateResult = { migrated: number; backupDir: string | null };

export async function migrateLegacyMemory(globalDir: string): Promise<MigrateResult> {
  const sides = await listSides(globalDir);
  const legacy = await findLegacy(globalDir, sides);
  if (legacy.length === 0) return { migrated: 0, backupDir: null };

  // 백업이 끝나지 않으면 아무것도 바꾸지 않는다.
  const backupDir = join(memoryBackupsRoot(globalDir), `migrate-${stamp()}`);
  await fsp.mkdir(backupDir, { recursive: true });
  for (const root of [profilesRoot(globalDir), projectsRoot(globalDir)]) {
    const exists = await fsp.stat(root).then((s) => s.isDirectory()).catch(() => false);
    if (exists) await fsp.cp(root, join(backupDir, root.split(/[\\/]/).pop()!), { recursive: true });
  }

  // 이름은 전역과 각 프로젝트를 통틀어 겹치지 않아야 한다. 전역 이름은 모든 프로젝트와 함께 서므로
  // 전역을 먼저 정하고, 프로젝트 이름은 전역과 그 프로젝트 안에서만 겹침을 본다.
  const namesOf = new Map<string, Set<string>>();
  const keyOf = (side: Side) => `${side.scope}:${side.profileId}`;
  for (const side of sides) {
    const existing = await fsp
      .readdir(profileDocsDir(globalDir, side.profileId, side.scope), { withFileTypes: true })
      .catch(() => []);
    const names = new Set<string>();
    for (const e of existing) {
      if (e.isFile() && e.name.endsWith('.md')) names.add(e.name.replace(/\.md$/, ''));
    }
    namesOf.set(keyOf(side), names);
  }
  const globalNames = () => {
    const all = new Set<string>();
    for (const side of sides) if (side.scope === 'global') for (const n of namesOf.get(keyOf(side))!) all.add(n);
    return all;
  };
  const allNames = () => {
    const all = new Set<string>();
    for (const set of namesOf.values()) for (const n of set) all.add(n);
    return all;
  };

  const ordered = [...legacy].sort((a, b) => (a.side.scope === b.side.scope ? 0 : a.side.scope === 'global' ? -1 : 1));
  let migrated = 0;
  for (const f of ordered) {
    const own = namesOf.get(keyOf(f.side))!;
    const taken = f.side.scope === 'global' ? allNames() : new Set([...globalNames(), ...own]);
    const name = pickName(f.slug, taken);
    own.add(name);

    const content = renderMemoryFile({
      name,
      description: sectionOf(f.raw, 'Summary').replace(/\s+/g, ' ').trim(),
      type: TYPE_OF_CATEGORY[f.category] ?? 'project',
      pinned: legacyPinned(f.raw),
      body: sectionOf(f.raw, 'Details'),
    });
    const target = join(profileDocsDir(globalDir, f.side.profileId, f.side.scope), `${name}.md`);
    await fsp.writeFile(target, content, 'utf8');
    if (target !== f.path) await fsp.rm(f.path, { force: true });
    migrated++;
  }

  for (const side of sides) {
    const docsDir = profileDocsDir(globalDir, side.profileId, side.scope);
    const entries = await fsp.readdir(docsDir, { withFileTypes: true }).catch(() => []);
    for (const e of entries) {
      if (!e.isDirectory()) continue;
      const left = await listMd(join(docsDir, e.name));
      if (left.length === 0) await fsp.rm(join(docsDir, e.name), { recursive: true, force: true });
    }
    await fsp.rm(join(profileDir(globalDir, side.profileId, side.scope), 'proposals'), { recursive: true, force: true });
    await syncProfileIndex(globalDir, side.profileId, side.scope);
  }
  return { migrated, backupDir };
}

import { strict as assert } from 'assert';
import { promises as fsp } from 'fs';
import { tmpdir } from 'os';
import { join } from 'path';
import {
  ensureDefaultProfile, getGlobalDir, profileDir, profilesRoot, profileDocsDir, profileIndexPath,
  addMemoryFile, updateMemoryFile, deleteMemoryFile, setDocPinned, readMemories,
  type MemorySide, type MemoryInput,
} from '@agentbridge/core';

async function tmpGlobal(): Promise<string> {
  const root = join(tmpdir(), `gctree-${process.pid}-${Date.now()}-${Math.random().toString(36).slice(2)}`);
  return getGlobalDir(root); // <root>/global
}
async function exists(p: string): Promise<boolean> {
  try { await fsp.stat(p); return true; } catch { return false; }
}

describe('globalStore.ensure', () => {
  it('ensureDefaultProfile: profiles/default 골격 생성 (profile.json/docs, index.md는 만들지 않음)', async () => {
    const g = await tmpGlobal();
    await ensureDefaultProfile(g);
    const d = profileDir(g, 'default');
    assert.ok(await exists(join(d, 'profile.json')));
    assert.equal(await exists(join(d, 'index.md')), false);
    assert.ok(await exists(join(d, 'docs')));
  });
  it('멱등 — 두 번 호출해도 안전', async () => {
    const g = await tmpGlobal();
    await ensureDefaultProfile(g);
    await fsp.writeFile(join(profileDir(g, 'default'), 'docs', 'marker'), 'keep', 'utf8');
    await ensureDefaultProfile(g); // 두 번째는 기존 보존
    assert.equal(await fsp.readFile(join(profileDir(g, 'default'), 'docs', 'marker'), 'utf8'), 'keep');
  });
  it('publish 후 .tmp-default-* 잔여 없음', async () => {
    const g = await tmpGlobal();
    await ensureDefaultProfile(g);
    const left = (await fsp.readdir(profilesRoot(g))).filter((n) => n.startsWith('.tmp-default-'));
    assert.deepEqual(left, []);
  });
});

// 0.11.0 spec/02 §1~§2 — 쓰기는 승인 없이 바로 반영되고, 쓸 때마다 목차가 맞춰진다.
const G: MemorySide = { scope: 'global', profileId: 'default' };
const P: MemorySide = { scope: 'project', profileId: 'repo' };
const mem = (name: string, over: Partial<MemoryInput> = {}): MemoryInput => ({
  name, description: `${name} 설명`, type: 'feedback', body: `${name} 본문`, ...over,
});
const index = (g: string, side: MemorySide) => fsp.readFile(profileIndexPath(g, side.profileId, side.scope), 'utf8');

describe('globalStore — 기억 쓰기', () => {
  it('add는 docs/<name>.md를 바로 쓰고 목차에 그 줄을 싣는다', async () => {
    const g = await tmpGlobal();
    await addMemoryFile(g, G, mem('release-flow'), [G, P]);
    assert.ok(await exists(join(profileDocsDir(g, 'default'), 'release-flow.md')));
    assert.match(await index(g, G), /^- release-flow — release-flow 설명$/m);
  });

  it('전역에 있는 이름으로 프로젝트에 add하면 거절하고 아무것도 쓰지 않는다', async () => {
    const g = await tmpGlobal();
    await addMemoryFile(g, G, mem('release-flow'), [G, P]);
    await assert.rejects(addMemoryFile(g, P, mem('release-flow'), [G, P]), /이미 전역 기억에 있다/);
    assert.equal(await exists(join(profileDocsDir(g, 'repo', 'project'), 'release-flow.md')), false);
  });

  it('update --name은 새 파일을 쓰고 옛 파일과 옛 목차 줄을 남기지 않는다', async () => {
    const g = await tmpGlobal();
    await addMemoryFile(g, G, mem('old-name'), [G]);
    await updateMemoryFile(g, [G], 'old-name', { name: 'new-name' });
    const docs = profileDocsDir(g, 'default');
    assert.equal(await exists(join(docs, 'old-name.md')), false);
    assert.equal((await readMemories(g, 'default')).map((r) => r.body).join(), 'old-name 본문');
    const idx = await index(g, G);
    assert.match(idx, /^- new-name — /m);
    assert.doesNotMatch(idx, /old-name —/);
  });

  it('delete는 파일과 목차 줄을 함께 없앤다', async () => {
    const g = await tmpGlobal();
    await addMemoryFile(g, G, mem('a'), [G]);
    await addMemoryFile(g, G, mem('b'), [G]);
    await deleteMemoryFile(g, [G], 'a');
    assert.equal(await exists(join(profileDocsDir(g, 'default'), 'a.md')), false);
    const idx = await index(g, G);
    assert.doesNotMatch(idx, /^- a — /m);
    assert.match(idx, /^- b — /m);
  });
});

describe('globalStore — 목차와 고정', () => {
  it('고정 항목은 Pinned 절에만 싣고, 나머지는 user·feedback·project·reference 순으로 묶는다', async () => {
    const g = await tmpGlobal();
    await addMemoryFile(g, G, mem('r1', { type: 'reference' }), [G]);
    await addMemoryFile(g, G, mem('u1', { type: 'user' }), [G]);
    await addMemoryFile(g, G, mem('f1', { type: 'feedback' }), [G]);
    await setDocPinned(g, 'default', 'global', join(profileDocsDir(g, 'default'), 'f1.md'), true);
    const idx = await index(g, G);
    assert.equal(
      idx,
      ['#### Pinned', '', '- f1 — f1 설명', '', '#### user', '', '- u1 — u1 설명', '',
        '#### reference', '', '- r1 — r1 설명', ''].join('\n'),
    );
  });

  it('고정 토글은 설명·본문을 바꾸지 않고, 고친 뒤에도 고정이 남는다', async () => {
    const g = await tmpGlobal();
    await addMemoryFile(g, G, mem('pin-me', { description: '설명: 콜론 포함' }), [G]);
    const path = join(profileDocsDir(g, 'default'), 'pin-me.md');
    await setDocPinned(g, 'default', 'global', path, true);
    await updateMemoryFile(g, [G], 'pin-me', { body: '새 본문' });
    const [rec] = await readMemories(g, 'default');
    assert.equal(rec!.pinned, true);
    assert.equal(rec!.description, '설명: 콜론 포함');
    assert.equal(rec!.body, '새 본문');
  });
});

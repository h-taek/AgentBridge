// 0.5.0 6단계 — 기억 패널의 명령 접기.
//
// 웹뷰 스크립트는 템플릿 문자열 안이라 tsc도 mocha도 안 본다. 그래서 검증할 값은 호스트에서
// 만들어 넘기고, 웹뷰는 받은 것을 그리기만 한다.
import { strict as assert } from 'assert';
import {
  collapseCommand,
  orderMemoryRows,
  isProfileDocPath,
  toArchiveCard,
  toHookBadgeItems,
} from '../src/views/memoryPanelModel';

describe('orderMemoryRows', () => {
  const row = (name: string, type: string, pinned: boolean) =>
    ({ name, description: '', type, path: `/p/${name}.md`, pinned });

  it('고정을 앞으로, 나머지는 user·feedback·project·reference 순으로, 묶음 안은 들어온 순서로', () => {
    const out = orderMemoryRows([
      row('a', 'reference', false),
      row('b', 'feedback', false),
      row('c', 'reference', true),
      row('d', 'user', false),
      row('e', 'feedback', false),
    ]);
    assert.deepEqual(out.map((r) => r.name), ['c', 'd', 'b', 'e', 'a']);
  });
});

describe('collapseCommand', () => {
  it('앞 두 낱말만 남긴다', () => {
    assert.equal(collapseCommand('git status --short'), 'git status');
  });

  it('플래그도 낱말로 센다 — 따옴표나 경로를 구분하려 들지 않는다', () => {
    assert.equal(collapseCommand('grep -rn "showWarningMessage" apps/extension/src'), 'grep -rn');
    assert.equal(collapseCommand("sed -n '440,660p' memoryPanel.ts"), 'sed -n');
  });

  it('낱말이 둘 이하면 그대로 둔다', () => {
    assert.equal(collapseCommand('npm test'), 'npm test');
    assert.equal(collapseCommand('npm'), 'npm');
  });

  it('여러 칸 띄어쓰기와 줄바꿈에서도 낱말로 센다', () => {
    assert.equal(collapseCommand('  sed   -n   x  '), 'sed -n');
    assert.equal(collapseCommand('cd apps/extension &&\nnpm test'), 'cd apps/extension');
  });

  it('빈 문자열은 빈 문자열이다 — 없는 명령을 만들어내지 않는다', () => {
    assert.equal(collapseCommand(''), '');
    assert.equal(collapseCommand('   '), '');
  });
});

describe('isProfileDocPath', () => {
  const docsDir = '/tmp/agentbridge/global/profiles/default/docs';

  it('프로필 docs 아래 .md 파일만 허용한다', () => {
    assert.equal(isProfileDocPath(docsDir, `${docsDir}/conventions/no-emoji.md`), true);
    assert.equal(isProfileDocPath(docsDir, `${docsDir}/flat.md`), true);
  });

  it('docs 안의 .md는 문서 경로다 — index.md라는 이름이어도', () => {
    assert.equal(isProfileDocPath(docsDir, `${docsDir}/index.md`), true);
  });

  it('프로필 폴더 바깥(폴더 맨 위 index.md 포함), 상위 탈출(..), 비-md 파일은 거른다', () => {
    assert.equal(isProfileDocPath(docsDir, '/tmp/agentbridge/global/profiles/default/index.md'), false);
    assert.equal(isProfileDocPath(docsDir, `${docsDir}/../index.md`), false);
    assert.equal(isProfileDocPath(docsDir, `${docsDir}/../../other.md`), false);
    assert.equal(isProfileDocPath(docsDir, `${docsDir}/conventions/note.txt`), false);
    assert.equal(isProfileDocPath(docsDir, docsDir), false);
    assert.equal(isProfileDocPath(docsDir, ''), false);
  });
});

describe('toArchiveCard · toHookBadgeItems', () => {
  const snapshot = {
    name: 'compressed_1.jsonl', archivedAt: '2026-09-01T00:00:00.000Z', turnCount: 3,
    ir: {
      contextId: 'c', meta: { createdAt: 'a', updatedAt: '2026-08-31T00:00:00.000Z', lastModel: 'claude', workspacePath: '/r' },
      intent: { goal: '목표 하나' },
      decisions: [{}, {}], files: [{}], commands: [], tests: [{}], pending: [{}, {}, {}],
    },
  } as unknown as Parameters<typeof toArchiveCard>[0];

  it('스냅샷 한 장을 목표·갱신 시각·항목 수로 줄인다', () => {
    assert.deepEqual(toArchiveCard(snapshot), {
      intentGoal: '목표 하나',
      updatedAt: '2026-08-31T00:00:00.000Z',
      counts: { decisions: 2, files: 1, commands: 0, tests: 1, pending: 3 },
    });
  });

  it('훅 문제는 웹뷰가 읽는 model 필드로 옮긴다', () => {
    assert.deepEqual(toHookBadgeItems([{ harness: 'codex', kind: 'install', reason: '설치 실패' }]), [
      { model: 'codex', reason: '설치 실패' },
    ]);
  });
});

// 버전 비교 — 견본 표는 core · 데스크톱(crates/shared/src/version.rs)과 익스텐션 두 구현이 함께 읽는다(spec/03 2.2절).
// 둘이 갈라지면 같은 두 버전을 두고 한쪽은 core를 바꾸고 한쪽은 화면 업데이트를 안내한다.
import * as assert from 'assert';
import { mkdirSync, mkdtempSync, readFileSync, rmSync } from 'fs';
import { tmpdir } from 'os';
import { join } from 'path';
import { compareVersions, oldExtensionHoldsData } from '../src/core/coreInstall';

const cases: { a: string; b: string; expected: number }[] = JSON.parse(
  readFileSync(join(__dirname, '../../../packages/ui/test/fixtures/version-cases.json'), 'utf8'),
);

describe('compareVersions', () => {
  it('견본 표의 순서를 따른다', () => {
    for (const c of cases) assert.strictEqual(compareVersions(c.a, c.b), c.expected, `${JSON.stringify(c.a)} vs ${JSON.stringify(c.b)}`);
  });
});

// 잡는 결함: 옛 익스텐션이 같은 창에서 켜지는 중에 데이터를 옮겨, 옛 익스텐션이 빈 저장소를 새로 만들고 대화가 둘로 갈라진다. 반대로
// 마지막 판(기능 없음)이나 이미 옮긴 뒤의 옛 익스텐션 때문에 영영 붙지 못한다.
it('옛 익스텐션이 같은 창에 있으면 아직 옮기지 않은 데이터를 두고 기다린다', () => {
  const home = mkdtempSync(join(tmpdir(), 'ergane-old-'));
  try {
    mkdirSync(join(home, 'agentbridge'));
    assert.strictEqual(oldExtensionHoldsData('./out/extension.js', home), true);
    assert.strictEqual(oldExtensionHoldsData(undefined, home), false);
    mkdirSync(join(home, 'ergane'));
    assert.strictEqual(oldExtensionHoldsData('./out/extension.js', home), false);
  } finally {
    rmSync(home, { recursive: true, force: true });
  }
});

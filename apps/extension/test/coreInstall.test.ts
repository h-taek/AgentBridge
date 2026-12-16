// 버전 비교 — 견본 표는 core(install/version.rs)·익스텐션·데스크톱(core_link) 세 구현이 함께 읽는다(spec/03 2.2절).
// 셋이 갈라지면 같은 두 버전을 두고 한쪽은 core를 바꾸고 한쪽은 화면 업데이트를 안내한다.
import * as assert from 'assert';
import { readFileSync } from 'fs';
import { join } from 'path';
import { compareVersions } from '../src/core/coreInstall';

const cases: { a: string; b: string; expected: number }[] = JSON.parse(
  readFileSync(join(__dirname, '../../../packages/ui/test/fixtures/version-cases.json'), 'utf8'),
);

describe('compareVersions', () => {
  it('견본 표의 순서를 따른다', () => {
    for (const c of cases) assert.strictEqual(compareVersions(c.a, c.b), c.expected, `${JSON.stringify(c.a)} vs ${JSON.stringify(c.b)}`);
  });
});

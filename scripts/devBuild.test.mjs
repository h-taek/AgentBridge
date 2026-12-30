import { describe, it } from 'node:test';
import { strict as assert } from 'node:assert';
import { execFileSync } from 'node:child_process';
import { mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { claimDevNumber } from './devBuild.mjs';

describe('pre-release build number', () => {
  // 잡는 결함: 한 커밋에서 만든 두 제품의 번호가 갈리거나, 새 커밋이 옛 번호를 다시 써(태그 이름을 글자 순으로 골라 10 다음이 10)
  // 새 빌드가 깔리지 않는다. 커밋하지 않은 변경이 태그의 커밋과 다른 빌드로 나간다. 기대값: spec/03 2.2절.
  it('keeps one number per commit, counts up numerically, and refuses uncommitted changes', (t) => {
    const repo = mkdtempSync(join(tmpdir(), 'ergane-devbuild-'));
    t.after(() => rmSync(repo, { recursive: true, force: true }));
    const git = (...args) => execFileSync('git', ['-c', 'user.name=t', '-c', 'user.email=t@t', ...args], { cwd: repo, encoding: 'utf8' }).trim();
    const commit = () => git('commit', '-q', '--allow-empty', '-m', 'x');
    git('init', '-q');
    writeFileSync(join(repo, 'Cargo.toml'), '[workspace.package]\nversion = "0.13.0"\n');
    git('add', '.');
    commit();

    assert.equal(claimDevNumber(repo), 1);
    assert.equal(git('tag', '--points-at', 'HEAD'), 'dev/0.13.0-dev.1');
    assert.equal(claimDevNumber(repo), 1);

    for (const n of [9, 10]) {
      commit();
      git('tag', `dev/0.13.0-dev.${n}`);
    }
    commit();
    assert.equal(claimDevNumber(repo), 11);

    writeFileSync(join(repo, 'new-source'), '');
    assert.throws(() => claimDevNumber(repo), /커밋하지 않은/);
  });
});

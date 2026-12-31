// 발행 전에 시험으로 설치하는 빌드(미리 빌드)의 번호(spec/03 2.2절). 익스텐션 · 데스크톱 · core의 버전 뒤에 `-dev.<번호>`를 붙인다.
// 번호는 빌드한 커밋에 단 로컬 태그 `dev/<core 버전>-dev.<번호>`로 센다(push하지 않는다). 같은 커밋에서 만드는 빌드는 같은 번호이고,
// 새 커밋은 지금까지의 가장 큰 번호에 1을 더한다.
import { execFileSync } from 'node:child_process';
import { readFileSync } from 'node:fs';
import { join } from 'node:path';

/** Cargo.toml의 [workspace.package] version. */
export function coreVersion(repo) {
  const toml = readFileSync(join(repo, 'Cargo.toml'), 'utf8');
  const section = toml.split(/^\[/m).find((s) => s.startsWith('workspace.package]'));
  const v = section?.match(/^version\s*=\s*"([^"]+)"/m)?.[1];
  if (!v) throw new Error('Cargo.toml [workspace.package]에 version이 없다');
  return v;
}

/** 지금 커밋의 미리 빌드 번호. 태그가 없으면 단다. 커밋하지 않은 변경이 있으면 거절한다. */
export function claimDevNumber(repo) {
  const git = (...args) => execFileSync('git', args, { cwd: repo, encoding: 'utf8' }).trim();
  if (git('status', '--porcelain')) throw new Error('커밋하지 않은 변경이 있다. 미리 빌드는 커밋한 것만 만든다');
  const numbers = (...args) =>
    git('tag', ...args)
      .split('\n')
      .flatMap((tag) => tag.match(/^dev\/.+-dev\.(\d+)$/)?.[1] ?? [])
      .map(Number);
  const here = numbers('--points-at', 'HEAD');
  if (here.length > 0) return Math.max(...here);
  const next = Math.max(0, ...numbers('--list', 'dev/*')) + 1;
  git('tag', `dev/${coreVersion(repo)}-dev.${next}`);
  return next;
}

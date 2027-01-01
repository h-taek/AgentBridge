// 플러그인 시험이 `ergane` 대신 부르게 할 가짜 프로그램(crates/core/tests/fake). 두 운영체제가 같이 쓴다.
import { execFileSync } from 'node:child_process';
import { appendFileSync, copyFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';

const repo = fileURLToPath(new URL('..', import.meta.url));

/** 가짜 프로그램을 빌드하고 그 경로를 준다. */
function build() {
  const args = ['build', '-q', '-p', 'ergane-core', '--bin', 'ergane-fake', '--message-format', 'json'];
  const out = execFileSync('cargo', args, { cwd: repo, encoding: 'utf8', maxBuffer: 1 << 28, stdio: ['ignore', 'pipe', 'ignore'] });
  const made = out.split('\n').filter((l) => l.includes('"compiler-artifact"')).map((l) => JSON.parse(l).executable);
  return made.filter(Boolean).at(-1);
}

/** `path`에 `steps`를 하는 실행 파일을 둔다(`ergane_platform::testing::write_fake`와 같은 모양). 확장자까지 붙인 경로를 준다. */
export function writeFake(path, steps) {
  const exe = build();
  const file = path + (exe.endsWith('.exe') ? '.exe' : '');
  copyFileSync(exe, file);
  const text = Buffer.from(steps.map((s) => `${s.join('\t')}\0`).join(''));
  const size = Buffer.alloc(8);
  size.writeBigUInt64LE(BigInt(text.length));
  appendFileSync(file, Buffer.concat([text, size, Buffer.from('ERGANE-FAKE-STEPS')]));
  return file;
}

// 호스트 대상만 VSIX에 싣는다. 다른 대상의 빌드가 폴더에 남아 있어도 패키지에 섞이지 않는다.
import { execFileSync } from 'node:child_process';
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { createRequire } from 'node:module';
import { tmpdir } from 'node:os';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { extensionTarget, windows } from './platform/win.mjs';

const repo = resolve(fileURLToPath(new URL('..', import.meta.url)));
const vsce = join(dirname(createRequire(import.meta.url).resolve('@vscode/vsce/package.json')), 'vsce');
const temp = mkdtempSync(join(tmpdir(), 'ergane-vsix-'));
try {
  const ignore = join(temp, '.vscodeignore');
  const other = windows ? 'ergane' : 'ergane.exe';
  writeFileSync(ignore, `${readFileSync(join(repo, '.vscodeignore'), 'utf8')}\napps/extension/bin/${other}\n`);
  execFileSync(process.execPath, [vsce, 'package', '--no-dependencies', '--target', extensionTarget,
    '--changelog-path', 'apps/extension/CHANGELOG.md', '--ignoreFile', ignore, ...process.argv.slice(2)],
  { cwd: repo, stdio: 'inherit' });
} finally {
  rmSync(temp, { recursive: true, force: true });
}

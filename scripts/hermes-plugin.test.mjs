// Hermes 플러그인(crates/core/src/install/hermes/)의 동작 시험. 플러그인이 Python이라 시험도 Python으로 돌린다.
import { execFileSync, spawnSync } from 'node:child_process';
import { mkdtempSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { test } from 'node:test';
import { writeFake } from './fakeProgram.mjs';

test('Hermes 플러그인', (t) => {
  const dir = mkdtempSync(join(tmpdir(), 'erg-hermes-'));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  const log = join(dir, 'hooks.log');
  const cli = writeFake(join(dir, 'ergane'), [['log-hook', log]]);
  const python = ['python3', 'python'].find((name) => spawnSync(name, ['--version']).status === 0);
  const file = fileURLToPath(new URL('./hermes_plugin_test.py', import.meta.url));
  execFileSync(python, ['-B', '-X', 'utf8', file, cli, log], { stdio: ['ignore', 'inherit', 'pipe'] });
});

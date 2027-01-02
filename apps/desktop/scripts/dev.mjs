#!/usr/bin/env node
// 개발 앱 실행(계획 2.1절): core 실행 파일과 제3자 고지를 데스크톱 대상으로 새로 만든 뒤 `tauri dev`를 띄운다.
// ERGANE_DEV_HOME이 없으면 $HOME/ergane-devhome을 넣는다(scripts/dev-home.mjs). 그래서 F5 창과
// 개발 앱이 같은 개발 core(<그 HOME>/ergane/dev)에 붙는다. 개발 앱은 한 기기에 하나만 띄운다.
import { spawn, spawnSync } from 'node:child_process';
import { createRequire } from 'node:module';
import { join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { devHome } from '../../../scripts/dev-home.mjs';

const desktop = resolve(fileURLToPath(new URL('..', import.meta.url)));
const repo = resolve(desktop, '../..');
const env = { ...process.env };
env.ERGANE_DEV_HOME = devHome(env);

// 익스텐션 쪽(apps/extension/bin, 루트 NOTICE)은 건드리지 않고 데스크톱 대상만 만든다.
for (const script of ['build-core.mjs', 'build-notice.mjs']) {
  const r = spawnSync(process.execPath, [join(repo, 'scripts', script), '--desktop'], { cwd: repo, env, stdio: 'inherit' });
  if (r.status !== 0) process.exit(r.status ?? 1);
}

// `pnpm`을 거치지 않는다. Windows의 `pnpm`은 `.cmd`라 셸 없이 띄우지 못한다.
const tauri = createRequire(join(desktop, 'package.json')).resolve('@tauri-apps/cli/tauri.js');
const child = spawn(process.execPath, [tauri, 'dev', ...process.argv.slice(2)], { cwd: desktop, env, stdio: 'inherit' });
for (const sig of ['SIGINT', 'SIGTERM']) process.on(sig, () => child.kill(sig));
child.on('exit', (code, signal) => process.exit(code ?? (signal ? 1 : 0)));

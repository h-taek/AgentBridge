#!/usr/bin/env node
// 개발 앱 실행(계획 2.1절): core 실행 파일과 제3자 고지를 새로 만든 뒤 `tauri dev`를 띄운다.
// AGENTBRIDGE_DEV_HOME이 없으면 $HOME/agentbridge-devhome을 넣는다(F5의 .vscode/launch.json과 같은 값). 그래서 F5 창과
// 개발 앱이 같은 개발 core(<그 HOME>/agentbridge/dev)에 붙는다. 개발 앱은 한 기기에 하나만 띄운다.
import { spawn, spawnSync } from 'node:child_process';
import { homedir } from 'node:os';
import { join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const desktop = resolve(fileURLToPath(new URL('..', import.meta.url)));
const repo = resolve(desktop, '../..');
const env = { ...process.env };
env.AGENTBRIDGE_DEV_HOME ||= join(homedir(), 'agentbridge-devhome');

for (const script of ['build-core.mjs', 'build-notice.mjs']) {
  const r = spawnSync(process.execPath, [join(repo, 'scripts', script)], { cwd: repo, env, stdio: 'inherit' });
  if (r.status !== 0) process.exit(r.status ?? 1);
}

const child = spawn('pnpm', ['exec', 'tauri', 'dev', ...process.argv.slice(2)], { cwd: desktop, env, stdio: 'inherit' });
for (const sig of ['SIGINT', 'SIGTERM']) process.on(sig, () => child.kill(sig));
child.on('exit', (code, signal) => process.exit(code ?? (signal ? 1 : 0)));

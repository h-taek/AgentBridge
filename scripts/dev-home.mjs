// 개발 HOME. 개발 core(<개발 HOME>/agentbridge/dev)와 개발 앱의 검사 통로 소켓이 이 아래에 있다.
// AGENTBRIDGE_DEV_HOME이 있으면 그것이고, 없으면 $HOME/agentbridge-devhome이다(F5의 .vscode/launch.json과 같은 값).
// 개발 실행(apps/desktop/scripts/dev.mjs)과 검사 CLI(scripts/probe-desktop.mjs)가 같은 규칙을 쓰도록 한 곳에 둔다.
// 앱 쪽 규칙은 apps/desktop/src-tauri/src/probe_server.rs의 dev_home_from이다.
import { homedir } from 'node:os';
import { join } from 'node:path';

export function devHome(env = process.env) {
  return env.AGENTBRIDGE_DEV_HOME || join(homedir(), 'agentbridge-devhome');
}

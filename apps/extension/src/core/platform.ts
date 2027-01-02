// 익스텐션이 core 실행 파일과 통로를 찾는 운영체제별 규칙.
import { readFileSync } from 'fs';
import { join } from 'path';

export const coreExecutable = process.platform === 'win32' ? 'ergane.exe' : 'ergane';

export function coreEndpoint(root: string): string | null {
  if (process.platform !== 'win32') return join(root, 'core.sock');
  try {
    const info = JSON.parse(readFileSync(join(root, 'core.json'), 'utf8')) as { endpoint?: unknown };
    return typeof info.endpoint === 'string' && info.endpoint ? info.endpoint : null;
  } catch {
    return null;
  }
}

const windows = process.platform === 'win32';
export const terminalFonts = {
  windows: '"Cascadia Mono", Consolas, "Malgun Gothic", monospace',
  macos: 'Menlo, Monaco, "Courier New", monospace',
};

export function isolatedEnvironment(home: string, env: NodeJS.ProcessEnv): NodeJS.ProcessEnv {
  return { ...env, HOME: home, ...(windows ? {
    USERPROFILE: home,
    CODEX_HOME: join(home, '.codex'),
    APPDATA: join(home, 'AppData', 'Roaming'),
    LOCALAPPDATA: join(home, 'AppData', 'Local'),
  } : {}) };
}

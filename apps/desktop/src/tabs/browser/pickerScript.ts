import { installRecorder } from './page/recorder';
import { installAgent } from './page/agent';

// 일반 웹 페이지에 초기화 스크립트로 넣을 짚기 스크립트. core 뷰어가 워크스페이스 HTML에 넣는 것과 같은 번들(`packages/ui/dist/picker.js`)이고,
// 앞에 `window.__AB_TOP__=1`을 두면 최상위 창 모드로 돈다(packages/ui/src/picker/index.ts).
// 번들이 아직 없으면(ui 빌드 전) 빈 글을 돌려주고, 그때 페이지의 요소 짚기는 쓸 수 없다.
const bundles = import.meta.glob('../../../../../packages/ui/dist/picker.js', { query: '?raw', import: 'default' }) as Record<
  string,
  () => Promise<string>
>;

export async function loadPickerScript(): Promise<string> {
  const load = Object.values(bundles)[0];
  if (!load) return '';
  return `window.__AB_TOP__=1;${await load()}`;
}

export const AGENT_WORLD = 'agentbridge';
export const AGENT_HANDLER = 'agentbridge';

export async function worldScript(): Promise<string> {
  const load = Object.values(bundles)[0];
  return `window.__AB_WORLD__=1;${load ? await load() : ''};(${installAgent.toString()})();`;
}

export function pageScript(): string {
  return `(${installRecorder.toString()})();`;
}

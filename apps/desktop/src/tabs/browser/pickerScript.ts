import { installRecorder } from './page/recorder';
import { installAgent } from './page/agent';

// 격리 공간에서 core 뷰어와 같은 짚기 번들을 사용한다(packages/ui/src/picker/index.ts).
// 번들이 아직 없으면(ui 빌드 전) 빈 글을 돌려주고, 그때 페이지의 요소 짚기는 쓸 수 없다.
const bundles = import.meta.glob('../../../../../packages/ui/dist/picker.js', { query: '?raw', import: 'default' }) as Record<
  string,
  () => Promise<string>
>;

export const AGENT_WORLD = 'agentbridge';
export const AGENT_HANDLER = 'agentbridge';

export async function worldScript(): Promise<string> {
  const load = Object.values(bundles)[0];
  return `window.__AB_WORLD__=1;${load ? await load() : ''};(${installAgent.toString()})();`;
}

export function pageScript(): string {
  return `(${installRecorder.toString()})();`;
}

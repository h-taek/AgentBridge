// 고정폭 글꼴(앱 설정 font, 터미널·편집기·diff·md 코드 블록이 함께 쓴다). 기본은 SF Mono다.
// SF Mono는 macOS에 파일로만 있고 이름으로는 웹뷰에서 찾을 수 없다(일반 글자는 ui-monospace로 닿지만 터미널을 그리는 캔버스는
// 못 닿는다). 그래서 백엔드가 읽어 준 파일을 웹 글꼴로 건다. 못 읽으면 Menlo로 그린다.
import { call } from '../invoke';
import { hostOs } from '@ergane/ui/platform';
import { DEFAULT_MONO, SF_MONO } from './fontNames';
import { everyWindow } from './windows';

const FACE = 'Ergane SF Mono';
const FALLBACK = hostOs === 'windows' ? 'Consolas, "Malgun Gothic", monospace' : 'Menlo, Monaco, "Courier New", monospace';

let sfMono: Promise<boolean> | null = null;

/** SF Mono 파일을 웹 글꼴로 건다(한 번만). 걸었으면 true. */
export function loadSfMono(): Promise<boolean> {
  if (hostOs !== 'macos') return Promise.resolve(false);
  sfMono ??= (async () => {
    try {
      const b64 = await call<string>('fs_system_mono_font');
      const bytes = Uint8Array.from(atob(b64), (c) => c.charCodeAt(0));
      const face = new FontFace(FACE, bytes.buffer, { weight: '100 900' });
      await face.load();
      // 글꼴은 문서마다 따로 건다. 뒤에 여는 새 창에도 건다.
      everyWindow((w) => void w.document.fonts.add(face));
      return true;
    } catch {
      return false;
    }
  })();
  return sfMono;
}

/** 설정의 글꼴이 SF Mono인가(빈 값도 기본값인 SF Mono다). */
export function isSfMono(name: string): boolean {
  const n = name.trim();
  return hostOs === 'macos' && (n === '' || n === SF_MONO);
}

/** 설정의 글꼴 이름을 CSS·xterm에 쓰는 글꼴 목록으로 바꾼다. 비었거나 SF Mono면 건 웹 글꼴을 앞에 둔다. */
export function monoFamily(name: string): string {
  const n = name.trim().replace(/["\\]/g, '') || DEFAULT_MONO;
  const head = isSfMono(n) ? `"${FACE}", ui-monospace` : `"${n}"`;
  return `${head}, ${hostOs === 'windows' && n !== DEFAULT_MONO ? `"${DEFAULT_MONO}", ` : ''}${FALLBACK}`;
}

/** 설정의 글꼴을 건다. SF Mono면 파일을 다 걸 때까지 기다린 뒤 바꿔, 터미널이 잠시 다른 글꼴로 칸을 재지 않게 한다. */
export async function applyMonoFont(name: string): Promise<void> {
  if (isSfMono(name)) await loadSfMono();
  const f = monoFamily(name);
  document.documentElement.style.setProperty('--mono-font', f);
  window.dispatchEvent(new Event('ergane:typography'));
}

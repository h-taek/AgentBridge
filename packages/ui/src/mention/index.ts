// 세션 입력에 넣는 `@경로` 표기. 익스텐션 세션 탭(호스트)과 데스크톱 세션 탭이 함께 쓴다(spec/02 6.3절 '파일 끌어 놓기').
import type { Harness } from '../protocol/Harness.ts';

const IMAGE = /\.(png|jpe?g|gif|webp)$/i;
export const isImage = (path: string): boolean => IMAGE.test(path);

/**
 * 파일 하나를 세션 입력에 넣는 글자. 여러 개면 그대로 이어 붙인다. opencode와 hermes는 `@경로`의 그림을 첨부로 받지 않고, 그림의
 * 절대 경로 하나를 붙여넣었을 때만 받는다. codex도 그림은 절대 경로를 큰따옴표로 감싸 붙여넣어야 받는다. `dir`은 폴더인지다.
 */
export function insertion(abs: string, cwd: string | undefined, harness: Harness | null | undefined, dir = false): string {
  if (!dir && isImage(abs)) {
    if (harness === 'opencode' || harness === 'hermes') return `\x1b[200~${abs}\x1b[201~`;
    // codex는 큰따옴표 안의 `\"`와 `\\`를 셸처럼 푼다(실측). `$`와 백틱은 가리든 가리지 않든 그림으로 받는다(실측).
    if (harness === 'codex') return `\x1b[200~"${abs.replace(/[\\"]/g, '\\$&')}"\x1b[201~`;
  }
  return `${mention(abs, cwd)} `;
}

/**
 * 절대 경로 `abs`를 세션 입력의 `@경로`로 만든다. 세션 작업 폴더 `cwd` 안이면 상대 경로로 줄이고, 공백이 있으면 큰따옴표로
 * 감싸 안의 큰따옴표를 이스케이프한다.
 */
export function mention(abs: string, cwd: string | undefined): string {
  const base = cwd ? cwd.replace(/\/+$/, '') + '/' : null;
  const p = base && abs.startsWith(base) && abs.length > base.length ? abs.slice(base.length) : abs;
  return '@' + (/\s/.test(p) ? `"${p.replace(/"/g, '\\"')}"` : p);
}

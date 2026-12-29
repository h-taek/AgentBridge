// 주소 칸의 글이 무엇을 가리키는지 가른다(계획 D8, spec/02 6.3절). 순수 함수라 시험한다.
// - 워크스페이스 HTML: 절대 경로(`/…`·`~/…`)나 `file://`, 워크스페이스 뿌리 폴더 기준 상대 경로. 뿌리 안의 `.html`만 core 뷰어로 연다.
// - 웹 페이지: `http(s)://`로 시작하거나 호스트처럼 생긴 글(`localhost:5173`, `example.com/a`).
// 상대 경로는 첫 뿌리(레포 폴더) 기준이다. 추가 뿌리의 파일은 절대 경로로 연다.

export type Target =
  | { kind: 'file'; path: string; root: string }
  | { kind: 'web'; url: string }
  | { kind: 'error'; reason: 'empty' | 'notAddress' | 'notHtml' | 'outside' };

// core 뷰어 서버는 `.html` 파일에만 짚기 스크립트를 넣는다(익스텐션 뷰어도 `.html`만). `.htm`은 뷰어로 열지 않는다.
const HTML = /\.html$/i;

/** `/a/b/../c` → `/a/c`. 뿌리 밖으로 나가는 `..`은 그대로 남겨 뿌리 검사가 거른다. */
export function normalizePath(path: string): string {
  const out: string[] = [];
  for (const part of path.split('/')) {
    if (part === '' || part === '.') continue;
    if (part === '..') {
      if (out.length === 0) return '/..';
      out.pop();
    } else out.push(part);
  }
  return `/${out.join('/')}`;
}

/** 뿌리 폴더 중 이 파일을 품은 것(가장 깊은 것). 없으면 null. */
export function rootContaining(path: string, roots: readonly string[]): string | null {
  let best: string | null = null;
  for (const root of roots) {
    const r = root.replace(/\/+$/, '');
    if ((path === r || path.startsWith(`${r}/`)) && (best === null || r.length > best.length)) best = r;
  }
  return best;
}

function isLocalHost(host: string): boolean {
  return host === 'localhost' || /^127\./.test(host) || host === '[::1]' || host.endsWith('.localhost') || host.endsWith('.local');
}

/** 스킴 없는 글을 웹 주소로 만든다. 호스트처럼 보이지 않으면 null. */
function webUrl(text: string): string | null {
  if (/\s/.test(text)) return null;
  const host = text.split(/[/?#]/, 1)[0].replace(/:\d+$/, '');
  if (!/^(\[[0-9a-f:]+\]|[a-z0-9-]+(\.[a-z0-9-]+)*)$/i.test(host)) return null;
  if (!isLocalHost(host) && !host.includes('.')) return null;
  return `${isLocalHost(host) ? 'http' : 'https'}://${text}`;
}

export function classifyAddress(input: string, roots: readonly string[], home: string | null): Target {
  const text = input.trim();
  if (text === '') return { kind: 'error', reason: 'empty' };

  let path: string | null = null;
  if (/^https?:\/\//i.test(text)) return { kind: 'web', url: text };
  if (/^file:\/\//i.test(text)) {
    try {
      path = decodeURIComponent(new URL(text).pathname);
    } catch {
      return { kind: 'error', reason: 'notAddress' };
    }
  } else if (text.startsWith('/')) path = text;
  else if (text === '~' || text.startsWith('~/')) {
    if (home === null) return { kind: 'error', reason: 'notAddress' };
    path = `${home.replace(/\/+$/, '')}${text.slice(1)}`;
  } else if (HTML.test(text) && !text.includes('://')) {
    // 호스트가 아닌 상대 경로: 첫 뿌리 기준.
    const first = roots[0];
    if (first === undefined) return { kind: 'error', reason: 'outside' };
    path = `${first.replace(/\/+$/, '')}/${text}`;
  }

  if (path === null) {
    const url = webUrl(text);
    return url === null ? { kind: 'error', reason: 'notAddress' } : { kind: 'web', url };
  }
  const file = normalizePath(path);
  if (!HTML.test(file)) return { kind: 'error', reason: 'notHtml' };
  const root = rootContaining(file, roots);
  return root === null ? { kind: 'error', reason: 'outside' } : { kind: 'file', path: file, root };
}

/** 탭 data의 `address`가 파일 경로인가. 웹 주소는 `http(s)://`로 시작한다. */
export function isFileAddress(address: string): boolean {
  return address.startsWith('/');
}

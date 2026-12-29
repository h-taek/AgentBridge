// 경로 입력 칸의 순수 규칙. 원격 폴더 고르기(overlays/remote)와 검색 창의 경로로 열기(overlays/search)가 함께 쓴다.

/** 경로 입력 칸의 글을 보일 폴더와 그 안에서 거를 이름으로 나눈다. `/a/b/c` → `/a/b/`에서 `c`로 시작하는 것. */
export function splitTyped(text: string, home: string): { dir: string; name: string } {
  let path = text.trim();
  if (path === '~' || path.startsWith('~/')) path = `${home.replace(/\/$/, '')}${path.slice(1) || '/'}`;
  if (!path.startsWith('/')) path = `/${path}`;
  const at = path.lastIndexOf('/');
  return { dir: path.slice(0, at + 1), name: path.slice(at + 1) };
}

/** 맥의 파일 이름은 한글이 풀어 쓴 형태(NFD)일 수 있고 대소문자를 가리지 않는다. 친 글과 맞춰 볼 때 둘을 같게 만든다. */
export const foldName = (text: string): string => text.normalize('NFC').toLowerCase();

/** 이름이 `name`으로 시작하는 항목. 숨은 항목은 `.`으로 시작하는 이름을 쳤을 때만 보인다. */
export function entriesShown<T extends { name: string }>(entries: readonly T[], name: string): T[] {
  const q = foldName(name);
  return entries.filter((e) => foldName(e.name).startsWith(q) && (name.startsWith('.') || !e.name.startsWith('.')));
}

/** 한 단계 위. `/a/b/` → `/a/`, `/` → `/`. */
export const parentDir = (dir: string): string => dir.replace(/[^/]*\/$/, '') || '/';

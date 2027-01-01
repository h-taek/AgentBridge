// 경로 입력 칸의 순수 규칙. 원격 폴더 고르기(overlays/remote)와 검색 창의 경로로 열기(overlays/search)가 함께 쓴다.
import { path as paths } from '@ergane/ui/platform';

/** 경로 입력 칸의 글을 보일 폴더와 그 안에서 거를 이름으로 나눈다. `/a/b/c` → `/a/b/`에서 `c`로 시작하는 것. */
export function splitTyped(text: string, home: string): { dir: string; name: string } {
  let path = text.trim();
  if (paths.isWindows(path) || paths.isWindows(home)) path = path.replaceAll('\\', '/');
  if (path === '~' || path.startsWith('~/')) path = paths.join(home, path.slice(2));
  if (!paths.isAbsolute(path)) path = paths.join('/', path);
  const cut = path.lastIndexOf('/') + 1;
  const name = path.slice(cut);
  // C:나 //server/share로 뿌리를 입력한 경우에도 그 뿌리의 목록을 연다.
  if (paths.isWindows(path) && name !== '.' && name !== '..') {
    const absolute = paths.read(path);
    if (paths.parent(absolute) === null) return { dir: paths.join(absolute, ''), name: '' };
  }
  const folder = paths.normalize(path.slice(0, cut)) ?? '/';
  return { dir: paths.join(folder, ''), name };
}

/** 맥의 파일 이름은 한글이 풀어 쓴 형태(NFD)일 수 있고 대소문자를 가리지 않는다. 친 글과 맞춰 볼 때 둘을 같게 만든다. */
export const foldName = (text: string): string => text.normalize('NFC').toLowerCase();

/** 이름이 `name`으로 시작하는 항목. 숨은 항목은 `.`으로 시작하는 이름을 쳤을 때만 보인다. */
export function entriesShown<T extends { name: string }>(entries: readonly T[], name: string): T[] {
  const q = foldName(name);
  return entries.filter((e) => foldName(e.name).startsWith(q) && (name.startsWith('.') || !e.name.startsWith('.')));
}

/** 한 단계 위. `/a/b/` → `/a/`, `/` → `/`. */
export const parentDir = (dir: string): string => paths.join(paths.parent(dir) ?? dir, '');

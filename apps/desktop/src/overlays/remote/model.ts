// 원격 연결 창의 순수 규칙: 경로 입력 칸 읽기, `ssh` 지문 물음 읽기.

import { collator } from '../../panels/files/tree';

/** 경로 입력 칸의 글을 보일 폴더와 그 안에서 거를 이름으로 나눈다. `/a/b/c` → `/a/b/`에서 `c`로 시작하는 것. */
export function splitTyped(text: string, home: string): { dir: string; name: string } {
  let path = text.trim();
  if (path === '~' || path.startsWith('~/')) path = `${home.replace(/\/$/, '')}${path.slice(1) || '/'}`;
  if (!path.startsWith('/')) path = `/${path}`;
  const at = path.lastIndexOf('/');
  return { dir: path.slice(0, at + 1), name: path.slice(at + 1) };
}

/** 그 폴더에서 보일 하위 폴더. 숨김 폴더는 `.`으로 시작하는 이름을 쳤을 때만 보인다. */
export function foldersShown(entries: readonly { name: string; isDir: boolean }[], name: string): string[] {
  const q = name.toLowerCase();
  return entries
    .filter((e) => e.isDir && e.name.toLowerCase().startsWith(q) && (name.startsWith('.') || !e.name.startsWith('.')))
    .map((e) => e.name)
    .sort(collator.compare);
}

/** 한 단계 위. `/a/b/` → `/a/`, `/` → `/`. */
export const parentDir = (dir: string): string => dir.replace(/[^/]*\/$/, '') || '/';

/** 처음 보는 호스트 키 물음에서 `ED25519 SHA256:…`만 뽑는다. 못 찾으면 물음 그대로. */
export function fingerprint(prompt: string): string {
  const m = /(\S+) key fingerprint is:?\s+(\S+?)\.?(?:\s|$)/.exec(prompt);
  return m ? `${m[1]} ${m[2]}` : prompt;
}

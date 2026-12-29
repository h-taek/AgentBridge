// 원격 연결 창의 순수 규칙: 고를 폴더 목록, `ssh` 지문 물음 읽기. 경로 입력 칸 읽기는 panels/files/typedPath.ts다.

import { collator } from '../../panels/files/tree';
import { entriesShown } from '../../panels/files/typedPath';

/** 그 폴더에서 보일 하위 폴더. */
export function foldersShown(entries: readonly { name: string; isDir: boolean }[], name: string): string[] {
  return entriesShown(entries, name)
    .filter((e) => e.isDir)
    .map((e) => e.name)
    .sort(collator.compare);
}

/** 처음 보는 호스트 키 물음에서 `ED25519 SHA256:…`만 뽑는다. 못 찾으면 물음 그대로. */
export function fingerprint(prompt: string): string {
  const m = /(\S+) key fingerprint is:?\s+(\S+?)\.?(?:\s|$)/.exec(prompt);
  return m ? `${m[1]} ${m[2]}` : prompt;
}

// 파일 끌어 놓기(스파이크 결정: Tauri 창 끌어 놓기 — 경로와 위치를 준다. 위치로 어느 탭인지 가른다). 백엔드가 끌어 놓기마다
// 묶음 id를 붙여 `drop:dropped`로 알린다(src-tauri/src/drop).
//   - 세션 탭: 묶음을 첨부로 접수하고(drop_accept), 파일은 drop_read(묶음 id와 경로)로 조각씩 읽어(more면 같은 경로로 다음
//     조각) 조각마다 core attachment.save로 이어 보내(크기 상한 없음, packages/ui/src/terminal/attach.ts) 저장한 뒤
//     돌려받은 경로를 `@경로`로 입력에 넣는다(spec/03 13.1절, 익스텐션과 같은 표기 — 세션 작업 폴더 안이면 상대 경로). 폴더는
//     저장하지 않고 그 경로를 넣는다. 끝나면 drop_done.
//   - 터미널 탭: VS Code 터미널처럼 끌어 놓은 경로를 셸 인용으로 그대로 넣는다(접수하지 않으므로 그 묶음은 읽을 수 없다).
import { listen } from '@tauri-apps/api/event';
import type { AttachPart } from '@agentbridge/ui/terminal';
import { call } from '../../invoke';
import { live } from './live';

export type Dropped = { kind: 'file'; dataBase64: string; more: boolean } | { kind: 'dir' };

/** 첫 조각(`first`)부터 그 파일의 조각을 차례로 낸다. 남은 것은 같은 경로를 다시 읽어 받는다. */
export function droppedParts(batch: number, path: string, first: Dropped & { kind: 'file' }): () => Promise<AttachPart> {
  let held: Dropped | null = first;
  return async () => {
    const got = held ?? (await readDropped(batch, path));
    held = null;
    if (got.kind !== 'file') throw new Error(`파일이 아니다: ${path}`);
    return { dataBase64: got.dataBase64, last: !got.more };
  };
}

export interface DropEvent {
  batch: number;
  paths: string[];
  /** 창 안 물리 픽셀. */
  position: { x: number; y: number };
}

/** @ 멘션 표기 — 공백이 있는 경로만 큰따옴표로 감싼다(익스텐션 quoteMentionPath와 같다). */
export function mentionPath(p: string): string {
  return /\s/.test(p) ? `"${p.replace(/"/g, '\\"')}"` : p;
}

/** 셸에 넣을 경로. 특수 문자가 있으면 작은따옴표로 감싼다. */
export function shellQuote(p: string): string {
  return /^[\w@%+=:,./-]+$/.test(p) ? p : `'${p.replace(/'/g, `'\\''`)}'`;
}

/** 세션 작업 폴더 안이면 상대 경로, 아니면 절대 경로. */
export function relativeTo(cwd: string | undefined, abs: string): string {
  if (!cwd) return abs;
  const base = cwd.replace(/\/+$/, '') + '/';
  return abs.startsWith(base) && abs.length > base.length ? abs.slice(base.length) : abs;
}

export const acceptDrop = (batch: number) => call<void>('drop_accept', { batch });
export const readDropped = (batch: number, path: string) => call<Dropped>('drop_read', { batch, path });
export const finishDrop = (batch: number) => call<void>('drop_done', { batch });

let started = false;

/** 끌어 놓기 알림을 한 번 건다(첫 세션·터미널 탭이 뜰 때). */
export function listenDrops(): void {
  if (started) return;
  started = true;
  listen<DropEvent>('drop:dropped', (e) => {
    const { batch, paths, position } = e.payload;
    const ratio = window.devicePixelRatio || 1;
    const hit = document.elementFromPoint(position.x / ratio, position.y / ratio);
    const tabId = hit?.closest('[data-session-tab]')?.getAttribute('data-session-tab');
    const target = tabId ? live.get(tabId) : undefined;
    if (target && paths.length > 0) void target.dropPaths(batch, paths);
  }).catch(() => {
    started = false;
  });
}

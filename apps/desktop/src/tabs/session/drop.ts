// 파일 끌어 놓기(스파이크 결정: Tauri 창 끌어 놓기 이벤트 — 경로와 위치를 준다. 위치로 어느 탭인지 가른다).
//   - 세션 탭: 파일은 백엔드 drop_read(마지막 끌어 놓기 묶음만 읽는다)로 읽어 core attachment.save로 저장하고, 돌려받은
//     경로를 `@경로`로 입력에 넣는다(spec/03 13.1절, 익스텐션과 같은 표기 — 세션 작업 폴더 안이면 상대 경로). 폴더는 저장하지
//     않고 그 경로를 그대로 넣는다.
//   - 터미널 탭: VS Code 터미널처럼 끌어 놓은 경로를 셸 인용으로 그대로 넣는다(저장하지 않는다).
import { getCurrentWebview } from '@tauri-apps/api/webview';
import { call } from '../../invoke';
import { live } from './live';

export type Dropped = { kind: 'file'; dataBase64: string } | { kind: 'dir' };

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

export const readDropped = (path: string) => call<Dropped>('drop_read', { path });

let started = false;

/** 창 끌어 놓기를 한 번 건다(첫 세션·터미널 탭이 뜰 때). */
export function listenDrops(): void {
  if (started) return;
  started = true;
  void getCurrentWebview()
    .onDragDropEvent((e) => {
      if (e.payload.type !== 'drop') return;
      const ratio = window.devicePixelRatio || 1;
      const hit = document.elementFromPoint(e.payload.position.x / ratio, e.payload.position.y / ratio);
      const tabId = hit?.closest('[data-session-tab]')?.getAttribute('data-session-tab');
      const target = tabId ? live.get(tabId) : undefined;
      if (target && e.payload.paths.length > 0) void target.dropPaths(e.payload.paths);
    })
    .catch(() => {
      started = false;
    });
}

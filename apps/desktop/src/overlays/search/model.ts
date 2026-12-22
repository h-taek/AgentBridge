// 검색 창의 순수 규칙(spec/02 6.4절): 입력 해석, 묶음별 결과 줄 만들기, 찾은 글자 나누기. 화면(Search.tsx)과 core·파일 요청은 모른다.
import type { Harness, SearchConversationHit, SessionActivity, SessionListItem } from '@agentbridge/ui/protocol';
import type { ContextDoc } from '../../state/model';
import { toEntries } from '../../shell/sessionRows';
import { formatKeybinding, type Command } from '../../commands/registry';
import type { FsFound } from '../../panels/files/api';

export type GroupId = 'sessions' | 'conversations' | 'files' | 'recent' | 'commands';
/** 화면에 보이는 묶음 순서. 'recent'(최근 실행한 명령)는 명령만 찾을 때('>')만 찬다. */
export const GROUPS: readonly GroupId[] = ['sessions', 'conversations', 'files', 'recent', 'commands'];

/** 명령 팔레트 위에 보이는 최근 실행 명령 수. */
export const RECENT_LIMIT = 3;

/** ↵가 여는 곳. */
export type Target =
  | { kind: 'session'; sessionId: string }
  | { kind: 'context'; workspacePath: string; doc: ContextDoc }
  | { kind: 'file'; path: string }
  | { kind: 'command'; id: string };

export interface Row {
  key: string;
  group: GroupId;
  title: string;
  sub: string;
  /** 지난 시간의 기준 시각(ISO). 파일·명령은 없다. */
  when?: string;
  /** 줄 끝 단축키를 키마다 나눈 것(['⌘', 'N']). 명령만. */
  keys?: string[];
  icon: 'chat' | 'file' | 'term';
  /** 세션 줄의 상태 점. */
  dot?: { harness: Harness; activity: SessionActivity; closed: boolean };
  target: Target;
  /** 세션 · 대화가 든 워크스페이스. 원격 표시에 쓴다. */
  at?: string;
}

export interface Parsed {
  /** '>'로 시작하면 명령만 찾는다. */
  commandsOnly: boolean;
  /** 찾는 글(앞뒤 공백 뺌). */
  text: string;
}

export function parseInput(raw: string): Parsed {
  if (raw.startsWith('>')) return { commandsOnly: true, text: raw.slice(1).trim() };
  return { commandsOnly: false, text: raw.trim() };
}

const fold = (s: string) => s.toLocaleLowerCase();
/** 대소문자를 가리지 않는 부분 문자열. 찾는 글이 비면 맞지 않는다. */
export const includes = (text: string, needle: string): boolean => needle !== '' && fold(text).includes(fold(needle));

export interface Piece {
  text: string;
  hit: boolean;
}

/** 찾은 글자를 강조할 조각으로 나눈다(대소문자 무시, 겹치지 않게 앞에서부터). */
export function highlight(text: string, needle: string): Piece[] {
  if (needle === '') return [{ text, hit: false }];
  const re = new RegExp(needle.replace(/[.*+?^${}()|[\]\\]/g, '\\$&'), 'giu');
  const out: Piece[] = [];
  let at = 0;
  for (const m of text.matchAll(re)) {
    if (m[0] === '') continue;
    if (m.index! > at) out.push({ text: text.slice(at, m.index), hit: false });
    out.push({ text: m[0], hit: true });
    at = m.index! + m[0].length;
  }
  if (at < text.length) out.push({ text: text.slice(at), hit: false });
  return out.length > 0 ? out : [{ text, hit: false }];
}

export interface WorkspaceInfo {
  path: string;
  workspaceId: string | null;
  title: string;
}

/** 세션: 열린 워크스페이스 전부의 이름(셸·정리된 서브는 왼쪽 목록처럼 뺀다). 마지막 활동이 최근인 것부터. */
export function sessionRows(
  workspaces: readonly WorkspaceInfo[],
  sessions: Readonly<Record<string, readonly SessionListItem[]>>,
  text: string,
): Row[] {
  const rows: Row[] = [];
  for (const w of workspaces) {
    for (const e of toEntries(sessions[w.path] ?? [])) {
      if (!includes(e.name, text)) continue;
      rows.push({
        key: `session:${e.sessionId}`,
        group: 'sessions',
        title: e.name,
        sub: w.title,
        when: e.lastActiveAt,
        icon: 'chat',
        dot: { harness: e.harness, activity: e.activity, closed: !e.open },
        target: { kind: 'session', sessionId: e.sessionId },
        at: w.path,
      });
    }
  }
  return rows.sort((a, b) => b.when!.localeCompare(a.when!));
}

/** 대화: core 결과 그대로의 순서. 워크스페이스를 못 찾은 요약·스냅샷 줄은 연 곳이 없으니 뺀다. */
export function conversationRows(hits: readonly SearchConversationHit[], workspaces: readonly WorkspaceInfo[]): Row[] {
  const rows: Row[] = [];
  hits.forEach((h, i) => {
    let target: Target | null = null;
    const path = workspaces.find((w) => w.workspaceId === h.workspaceId)?.path;
    if (h.source === 'turn') {
      if (h.sessionId) target = { kind: 'session', sessionId: h.sessionId };
    } else {
      if (path) {
        const doc: ContextDoc | null =
          h.source === 'ir' ? { kind: 'summary' } : h.snapshotName ? { kind: 'snapshot', name: h.snapshotName } : null;
        if (doc) target = { kind: 'context', workspacePath: path, doc };
      }
    }
    if (!target) return;
    rows.push({
      key: `conversation:${i}:${h.source}:${h.turnId ?? h.snapshotName ?? ''}`,
      group: 'conversations',
      title: h.title,
      sub: h.excerpt,
      when: h.updatedAt,
      icon: 'chat',
      target,
      at: path,
    });
  });
  return rows;
}

/**
 * 파일: 이름은 파일 이름, 내용은 뿌리 폴더 이름부터의 경로. 순서는 백엔드가 정한 그대로.
 * 하위 폴더가 추가 뿌리라 같은 파일이 두 뿌리에서 나오면 먼저 나온 한 줄로 합친다(VS Code 빠른 열기와 같음).
 */
export function fileRows(found: readonly FsFound[]): Row[] {
  const seen = new Set<string>();
  const rows: Row[] = [];
  for (const f of found) {
    if (seen.has(f.path)) continue;
    seen.add(f.path);
    rows.push({
      key: `file:${f.path}`,
      group: 'files',
      title: f.relative.slice(f.relative.lastIndexOf('/') + 1),
      sub: f.relative,
      icon: 'file',
      target: { kind: 'file', path: f.path },
    });
  }
  return rows;
}

/** '⇧⌘W' → ['⇧', '⌘', 'W']. 수식키 기호는 하나씩, 나머지는 키 하나다. */
export function splitKeys(formatted: string): string[] {
  const m = /^([⌃⌥⇧⌘]*)(.*)$/u.exec(formatted)!;
  return [...Array.from(m[1]), ...(m[2] ? [m[2]] : [])];
}

/**
 * 명령: 지금 쓸 수 있는(when) 명령 중 이름이나 하는 일에 글이 든 것. 글이 비면 전부(`>`만 친 경우). 검색 창을 여는 명령은 뺀다.
 * `alt`(영어 문구)가 있으면 영어 이름으로도 찾는다(한국어 화면에서 'reload'로 '창 다시 불러오기'를 찾는다).
 */
export function commandRows(
  commands: readonly Command[],
  text: string,
  tr: (key: string) => string,
  self: string,
  alt?: (key: string) => string,
): Row[] {
  return commands
    .filter((c) => c.id !== self && (!c.when || c.when()))
    .map((c) => ({ c, title: tr(c.titleKey), sub: tr(c.descKey), en: alt?.(c.titleKey) ?? '' }))
    .filter(({ title, sub, en }) => text === '' || includes(title, text) || includes(sub, text) || (en !== '' && includes(en, text)))
    .map(({ c, title, sub }) => ({
      key: `command:${c.id}`,
      group: 'commands' as const,
      title,
      sub,
      keys: c.keybinding ? splitKeys(formatKeybinding(c.keybinding)) : undefined,
      icon: 'term' as const,
      target: { kind: 'command' as const, id: c.id },
    }));
}

/**
 * 명령 줄에서 최근 실행한 것(recent, 최근 것이 앞)을 RECENT_LIMIT개까지 앞 묶음으로 뺀다. 뺀 줄은 명령 묶음에 다시 나오지 않는다.
 * 지금 못 쓰거나 찾는 글에 안 맞는 명령은 rows에 없으므로 최근 묶음에도 없다.
 */
export function splitRecent(rows: readonly Row[], recent: readonly string[]): { recent: Row[]; commands: Row[] } {
  const byId = new Map(rows.flatMap((r) => (r.target.kind === 'command' ? [[r.target.id, r] as const] : [])));
  const picked = recent.flatMap((id) => byId.get(id) ?? []).slice(0, RECENT_LIMIT);
  const keys = new Set(picked.map((r) => r.key));
  return { recent: picked.map((r) => ({ ...r, group: 'recent' as const })), commands: rows.filter((r) => !keys.has(r.key)) };
}

/** 묶음마다의 줄을 보이는 순서(세션 · 대화 · 파일 · 명령)로 한 목록에 편다. ↑↓·↵는 이 목록을 따른다. */
export function flatten(groups: Readonly<Record<GroupId, readonly Row[]>>): Row[] {
  return GROUPS.flatMap((g) => groups[g]);
}

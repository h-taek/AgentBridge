// 작업 공간 구성 파일(`layout.json`, spec/03 6.3절)의 순수 규칙: 읽기 · 검사 · 경로 풀기 · 고쳐 쓰기. 파일은 사용자와 에이전트도
// 고치므로 모르는 칸은 그대로 남긴다. 적힌 경로에는 기기가 없다. 화면이 쓰는 경로(core/ref.ts)로 풀 때 붙인다.
import { path as paths } from '@ergane/ui/platform';
import { containsPath, deviceOf, joinRef, pathKey, pathOf, refOf, relativeTo, samePath } from '../../core/ref';

export interface Section {
  name: string;
  items: string[];
}

/** 화면이 쓰는 구성. 경로는 기기가 붙은 절대 경로이고, 한 항목은 한 섹션에만 있다. */
export interface Layout {
  folders: string[];
  sections: Section[];
}

export const EMPTY: Layout = { folders: [], sections: [] };
export const EMPTY_TEXT = `${JSON.stringify(EMPTY, null, 2)}\n`;

type Raw = Record<string, unknown> & { folders?: string[]; sections?: (Record<string, unknown> & Section)[] };

const texts = (v: unknown): v is string[] => Array.isArray(v) && v.every((x) => typeof x === 'string');

/** 파일의 글을 읽는다. 틀린 형식이면 어디가 틀렸는지를 담은 오류를 던진다. */
export function parseLayout(text: string): Raw {
  const raw: unknown = JSON.parse(text);
  if (typeof raw !== 'object' || raw === null || Array.isArray(raw)) throw new Error('{ }');
  const { folders = [], sections = [] } = raw as Record<string, unknown>;
  if (!texts(folders) || !folders.every(paths.isAbsolute)) throw new Error('folders');
  if (!Array.isArray(sections)) throw new Error('sections');
  sections.forEach((s: unknown, i) => {
    const { name, items = [] } = (s ?? {}) as Record<string, unknown>;
    if (typeof name !== 'string' || !name.trim()) throw new Error(`sections[${i}].name`);
    if (!texts(items) || items.some((x) => !x)) throw new Error(`sections[${i}].items`);
  });
  return raw as Raw;
}

/** 적힌 경로를 화면 경로로. 상대 경로는 프로젝트 폴더 기준이다. */
function resolve(workspacePath: string, written: string): string {
  const folder = pathOf(workspacePath);
  const input = paths.isWindows(folder) ? written.replaceAll('\\', '/') : written;
  const absolute = paths.isAbsolute(input) ? input : paths.join(folder, input);
  return refOf(deviceOf(workspacePath), paths.normalize(absolute) ?? absolute);
}

export function resolveLayout(workspacePath: string, raw: Raw): Layout {
  const once = () => {
    const seen = new Set([pathKey(workspacePath)]);
    return (p: string) => {
      const key = pathKey(p);
      return !seen.has(key) && !!seen.add(key);
    };
  };
  const folder = once();
  const item = once();
  return {
    folders: (raw.folders ?? []).map((f) => resolve(workspacePath, f)).filter(folder),
    sections: (raw.sections ?? []).map((s) => ({
      name: s.name,
      items: (s.items ?? []).map((i) => resolve(workspacePath, i)).filter(item),
    })),
  };
}

export const layoutText = (raw: Raw): string => `${JSON.stringify(raw, null, 2)}\n`;

/** 폴더를 더한 글. 바뀐 것이 없으면 null. */
export function withFolders(workspacePath: string, raw: Raw, add: readonly string[]): Raw | null {
  const have = new Set([workspacePath, ...resolveLayout(workspacePath, raw).folders].map(pathKey));
  const fresh = add.filter((p) => !have.has(pathKey(p))).map(pathOf);
  return fresh.length ? { ...raw, folders: [...(raw.folders ?? []), ...fresh] } : null;
}

export function withoutFolder(workspacePath: string, raw: Raw, folder: string): Raw | null {
  const folders = (raw.folders ?? []).filter((f) => !samePath(resolve(workspacePath, f), folder));
  return folders.length === (raw.folders ?? []).length ? null : { ...raw, folders };
}

/** 이름을 바꾸거나 옮긴 항목과 그 아래 항목의 경로를 고친다. 상대 경로로 적힌 것은 프로젝트 안에 있는 한 상대 경로로 둔다. */
export function withMoved(workspacePath: string, raw: Raw, moves: readonly { from: string; to: string }[]): Raw | null {
  let changed = false;
  const fix = (written: string) => {
    let at = resolve(workspacePath, written);
    const before = at;
    for (const m of moves) {
      if (samePath(at, m.from)) at = m.to;
      else if (containsPath(m.from, at)) at = joinRef(m.to, relativeTo(m.from, at));
    }
    if (at === before) return written;
    changed = true;
    return !paths.isAbsolute(written) && containsPath(workspacePath, at) ? relativeTo(workspacePath, at) : pathOf(at);
  };
  const next: Raw = { ...raw };
  if (raw.folders) next.folders = raw.folders.map(fix);
  if (raw.sections) next.sections = raw.sections.map((s) => (s.items ? { ...s, items: s.items.map(fix) } : s));
  return changed ? next : null;
}

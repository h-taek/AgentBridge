// 설정 화면의 순수 규칙. 입력 범위, 순서 바꾸기, 인자 더하기, 페이지 거르기, 깨진 파일 판정을 모은다.
// 화면 구성요소와 core 호출은 여기 없다(시험이 바로 돈다).
import type { AssistantDetail, Harness, InstallItem, ModelTier, RefineModel, RefinePolicy, TerminalShell } from '@ergane/ui/protocol';

export const HARNESSES: readonly Harness[] = ['claude', 'codex', 'agy', 'opencode', 'hermes'];
/** 하니스 이름은 제품 이름이라 번역하지 않는다(목업 09). */
export const HARNESS_NAME: Record<Harness, string> = { claude: 'Claude Code', codex: 'Codex', agy: 'Antigravity', opencode: 'OpenCode', hermes: 'Hermes' };
/** 하니스 표시 이름. 모르는 하니스(새 core가 더한 값)는 받은 값 그대로(spec/03 2.2절). */
export const harnessName = (h: string): string => HARNESS_NAME[h as Harness] ?? h;

export const POLICIES: readonly RefinePolicy[] = ['active', 'priority', 'fixed', 'off'];
export const REFINE_MODELS: readonly RefineModel[] = ['default', 'smart', 'standard', 'light'];
export const DETAILS: readonly AssistantDetail[] = ['full', 'compact', 'minimal'];
export const TIERS: readonly ModelTier[] = ['frontier', 'smart', 'standard', 'light', 'off'];

/** 터미널 셸 고르기 칸의 고정 목록. 값 ''은 기본(core가 $SHELL·/bin/zsh를 고른다)이다. */
export const FIXED_SHELLS = ['/bin/zsh', '/bin/bash', '/bin/sh'] as const;

export const FONT_SIZE_RANGE = { min: 8, max: 32 } as const;
export const SNAPSHOT_RANGE = { min: 5, max: 100 } as const;

/** 정수만 받는다. 앞뒤 빈 칸은 떼고, 범위 밖이거나 정수가 아니면 null이다. */
export function parseRange(text: string, min: number, max: number): number | null {
  const t = text.trim();
  if (!/^\d+$/.test(t)) return null;
  const n = Number(t);
  return n >= min && n <= max ? n : null;
}

/** 항목 하나를 목록의 index 자리로 옮긴다. 목록의 원소 수는 그대로다. */
export function moveItem<T>(list: readonly T[], item: T, index: number): T[] {
  const rest = list.filter((x) => x !== item);
  rest.splice(index, 0, item);
  return rest;
}

/** 실행 인자 한 칩을 더한다. 앞뒤 빈 칸을 떼고 빈 것은 버린다. */
export function addToken(list: readonly string[], raw: string): string[] {
  const t = raw.trim();
  return t === '' ? [...list] : [...list, t];
}

/**
 * 클릭한 칩의 자리(index)에서 뺀다. 그 자리의 값이 화면에 그려진 값(expected)과 다르면 앞 편집이 자리를 바꾼 것이므로
 * 아무것도 빼지 않는다(같은 값이 다른 자리에 있다고 엉뚱한 칩을 지우지 않는다).
 */
export function removeAt(list: readonly string[], index: number, expected: string): string[] {
  if (list[index] !== expected) return [...list];
  return [...list.slice(0, index), ...list.slice(index + 1)];
}

/** 키 없는 오류는 파일 전체가 깨졌다는 뜻이다(명세 7절 •2). 키가 있는 오류는 그 키만 틀린 것이다. */
export function isWholeFileBroken(errors: readonly { key?: string; message: string }[]): boolean {
  return errors.some((e) => !e.key);
}

/** 셸 고르기 칸의 선택지. 설정 파일에 목록 밖 값이 있으면 그 값을 맨 뒤에 그대로 보인다(잃지 않게). */
export function shellOptions(current: string | null, available?: readonly TerminalShell[]): { value: string; label: string }[] {
  const shells = available ?? FIXED_SHELLS.map((path) => ({ path, name: path }));
  const options = [{ value: '', label: '' }, ...shells.map((s) => ({ value: s.path, label: s.name }))];
  if (current && !options.some((o) => o.value === current)) options.push({ value: current, label: current });
  return options;
}

/** 하니스 하나의 스킬 설치 요약. 그 하니스의 항목만 센다. */
export function skillSummary(items: readonly InstallItem[], harness: Harness): { installed: number; total: number } {
  const own = items.filter((i) => i.harness === harness);
  return { installed: own.filter((i) => i.installed).length, total: own.length };
}

export type PageId = 'general' | 'shortcuts' | 'agents' | 'models' | 'context' | 'codeGraph' | 'usage' | 'experimental' | 'appearance' | 'license' | 'hosts' | 'diagnostics';
export type GroupId = 'app' | 'ergane';

export const PAGE_GROUPS: readonly { id: GroupId; pages: readonly PageId[] }[] = [
  { id: 'app', pages: ['general', 'appearance', 'hosts', 'diagnostics', 'shortcuts', 'license'] },
  { id: 'ergane', pages: ['agents', 'models', 'context', 'codeGraph', 'usage', 'experimental'] },
];
/** 원격 호스트 탭에 보이는 페이지: 그 기기 core의 것만(spec/02 6.12절). */
export const HOST_PAGES: readonly PageId[] = ['agents', 'models', 'context', 'codeGraph', 'usage', 'experimental'];

/** 페이지마다 검색에 걸리는 문구 키(페이지 이름과 줄 이름). 키는 i18n 전체 키다. */
const K = (rest: string) => `settings.${rest}`;
export const PAGE_KEYS: Record<PageId, readonly string[]> = {
  general: [K('nav.general'), K('row.language'), K('row.restoreWindow'), K('row.confirmClose'), K('row.autoUpdate'), K('row.shell'), K('row.gpu')],
  shortcuts: [K('nav.shortcuts')],
  hosts: [K('nav.hosts')],
  diagnostics: [K('nav.diagnostics'), K('row.version'), K('row.uptime'), K('row.logs'), K('row.webInspector')],
  agents: [K('nav.agents'), K('row.binary'), K('row.login'), K('row.hooks'), K('row.skills'), K('row.launchArgs')],
  models: [K('nav.models'), K('row.tier')],
  context: [K('nav.context'), K('row.policy'), K('row.priority'), K('row.fixedHarness'), K('row.refineModel'), K('row.snapshots'), K('row.detail')],
  usage: [K('nav.usage'), K('row.session'), K('row.weekly')],
  codeGraph: [K('nav.codeGraph'), K('row.codeGraph')],
  experimental: [K('nav.experimental'), K('row.coordinator')],
  appearance: [K('nav.appearance'), K('row.snow'), K('row.transparency'), K('row.glass'), K('row.font'), K('row.fontSize'), K('row.lineHeight'), K('section.editor'), K('section.preview'), K('row.graphStyle')],
  license: [K('nav.license'), K('row.erganeLicense'), K('row.notice')],
};

/** 검색어가 빈 칸이면 모든 페이지, 아니면 페이지 이름이나 줄 이름 어디든 들어 있는 페이지만(대소문자 무시). */
export function matchPages(
  pages: readonly PageId[],
  query: string,
  label: (key: string) => string,
  keys: Partial<Record<PageId, readonly string[]>> = PAGE_KEYS,
): PageId[] {
  const q = query.trim().toLowerCase();
  if (q === '') return [...pages];
  return pages.filter((p) => (keys[p] ?? []).some((k) => label(k).toLowerCase().includes(q)));
}

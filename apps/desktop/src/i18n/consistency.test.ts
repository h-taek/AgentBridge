// 문구 사전과 코드가 어긋나지 않는지 본다: 코드가 부르는 키가 사전에 있는지, 코드가 이어 붙여 만드는 키(템플릿)가
// 표에 적힌 자리뿐인지와 그 값이 다 있는지, ko·en 짝이 맞는지, 아무도 안 쓰는 키가 남았는지, ko에 영문이 그대로 남은 값이
// 의도한 목록과 같은지.
import { readdirSync, readFileSync, statSync } from 'node:fs';
import { join, dirname, relative } from 'node:path';
import { fileURLToPath } from 'node:url';
import { describe, expect, it } from 'vitest';
import { GROUPS } from '../overlays/search/model';
import { DETAILS, PAGE_GROUPS, PAGE_KEYS, POLICIES } from '../screens/settings/model';

const APP = join(dirname(fileURLToPath(import.meta.url)), '..', '..');
const SRC = join(APP, 'src');
const I18N = join(SRC, 'i18n');

const flat = (o: Record<string, unknown>, prefix = '', out: Record<string, string> = {}): Record<string, string> => {
  for (const [k, v] of Object.entries(o)) {
    if (v !== null && typeof v === 'object') flat(v as Record<string, unknown>, `${prefix}${k}.`, out);
    else out[`${prefix}${k}`] = String(v);
  }
  return out;
};

/** 이름공간(파일 이름)마다 `<이름공간>.<키>`로 모은 사전. */
function dictionaries(): { ko: Record<string, string>; en: Record<string, string> } {
  const ko: Record<string, string> = {};
  const en: Record<string, string> = {};
  for (const f of readdirSync(I18N)) {
    const m = f.match(/^(.+)\.(ko|en)\.json$/);
    if (!m) continue;
    Object.assign(m[2] === 'ko' ? ko : en, flat(JSON.parse(readFileSync(join(I18N, f), 'utf8')), `${m[1]}.`));
  }
  return { ko, en };
}

/** 테스트가 아닌 앱 소스 전문(코드가 키를 부르는 곳을 찾는다). */
function sourceFiles(dir = SRC, out: string[] = []): string[] {
  for (const f of readdirSync(dir)) {
    const p = join(dir, f);
    if (statSync(p).isDirectory()) sourceFiles(p, out);
    else if (/\.(tsx?|jsx?|css)$/.test(f) && !/\.test\./.test(f)) out.push(p);
  }
  return out;
}

/** 코드가 이어 붙여 만드는 번역 키 자리. 파일마다 접두사 하나. `values`는 쓸 수 있는 값 전부(코드의 타입·배열과 같다),
 * 'open'이면 값 목록이 코드에 없다(core가 주는 이름이라 모르면 그 이름을 그대로 보인다) — 접두사로 키가 하나라도 있는지만 본다.
 * 새 템플릿 키 자리가 생기면 이 표에 한 줄 더해야 시험이 통과한다. */
const TIME_KEYS = ['now', 'minutes', 'hours', 'days'] as const; // shell/sessionRows.ts timeAgo
const DYNAMIC: { file: string; prefix: string; values: readonly string[] | 'open' }[] = [
  { file: 'tabs/pr/Body.tsx', prefix: 'pr.reviewer.', values: ['pending', 'approved', 'changes-requested', 'commented', 'dismissed'] }, // panels/github/api.ts ReviewerState
  { file: 'tabs/pr/Body.tsx', prefix: 'pr.method.', values: ['merge', 'squash', 'rebase'] }, // MergeMethod
  { file: 'tabs/pr/Body.tsx', prefix: 'pr.status.', values: ['open', 'closed', 'merged', 'draft'] }, // 상태 + 열린 초안(Body.tsx status())
  { file: 'tabs/pr/Body.tsx', prefix: 'pr.checks.', values: ['passed', 'pending', 'failed', 'unreadable'] }, // panels/github/api.ts Checks (none은 줄을 그리지 않아 키를 쓰지 않는다)
  { file: 'tabs/pr/Body.tsx', prefix: 'pr.', values: ['merge.merged', 'merge.closed', 'merge.draft', 'merge.checksFailed', 'merge.checksUnreadable', 'merge.conflict'] }, // tabs/pr/merge.ts mergeBlock
  { file: 'tabs/browser/Body.tsx', prefix: 'browser.err.', values: ['empty', 'notAddress', 'notHtml', 'outside'] }, // tabs/browser/address.ts reason
  { file: 'shell/LeftPanel.tsx', prefix: 'shell.time.', values: TIME_KEYS },
  { file: 'overlays/search/Search.tsx', prefix: 'shell.time.', values: TIME_KEYS },
  { file: 'screens/home/HomeBoard.tsx', prefix: 'shell.time.', values: TIME_KEYS },
  { file: 'overlays/search/Search.tsx', prefix: 'search.group.', values: GROUPS },
  { file: 'panels/github/Panel.tsx', prefix: 'github.group.', values: ['waiting', 'created', 'open', 'mine', 'createdIssues'] }, // panels/github/api.ts GroupKey
  { file: 'panels/git/actions.ts', prefix: 'git.step.', values: 'open' }, // 실패 단계 이름은 core가 준다
  { file: 'screens/settings/Settings.tsx', prefix: 'settings.group.', values: PAGE_GROUPS.map((g) => g.id) },
  { file: 'screens/settings/Settings.tsx', prefix: 'settings.nav.', values: PAGE_GROUPS.flatMap((g) => g.pages) },
  { file: 'screens/settings/pages/Usage.tsx', prefix: 'settings.usage.status.', values: ['unauthenticated', 'unavailable', 'unsupported', 'unknown'] }, // packages/ui UsageStatus, 'ok' 제외
  { file: 'screens/settings/pages/Context.tsx', prefix: 'settings.policy.', values: POLICIES },
  { file: 'screens/settings/pages/Context.tsx', prefix: 'settings.detail.', values: DETAILS },
  { file: 'screens/memory/MemoryScreen.tsx', prefix: 'memory.group.', values: ['pinned', 'user', 'feedback', 'project', 'reference'] }, // memory/model.ts groupEntries
  { file: 'screens/new-session/Pickers.tsx', prefix: 'newSession.effort.', values: 'open' }, // 추론 강도 이름은 모델 목록이 준다
  { file: 'screens/settings/model.ts', prefix: 'settings.', values: 'open' }, // K(rest) 키 만들기. 쓰는 키 목록은 PAGE_KEYS로 따로 본다
];

describe('문구 사전과 코드', () => {
  const { ko, en } = dictionaries();
  const namespaces = new Set(readdirSync(I18N).map((f) => f.match(/^(.+)\.ko\.json$/)?.[1]).filter((n): n is string => !!n));

  // 잡는 결함: 키 이름을 고치면서 코드 쪽을 못 고쳐, 화면에 'shell.foo.bar' 같은 키 이름이 그대로 뜬다.
  it('has every literal t(...) key in both languages', () => {
    const called = new Set<string>();
    for (const f of sourceFiles()) {
      for (const m of readFileSync(f, 'utf8').matchAll(/\bt\(\s*(['"`])([^'"`$]+)\1/g)) called.add(m[2]);
    }
    expect(called.size).toBeGreaterThan(100); // 탐색이 비면 아래 검사가 빈 말이 된다
    const missing = [...called].filter((k) => !(k in ko) || !(k in en)).sort();
    expect(missing).toEqual([]);
  });

  // 잡는 결함: 템플릿으로 만든 키가 표에 없는 자리에서 새로 생기면(키 이름이 바뀌었거나 값이 추가되었을 때) 사전과 어긋난 채 지나간다.
  // 표에 있는 자리가 코드에서 사라져도 표가 낡았다고 알린다.
  it('lists every template key site in the dynamic table and nothing else', () => {
    const found = new Set<string>();
    for (const f of sourceFiles()) {
      const file = relative(SRC, f);
      const text = readFileSync(f, 'utf8');
      for (const m of text.matchAll(/`([^`$]*)\$\{/g)) {
        // data-probe={`...`}는 검사 이름이지 번역 키가 아니다.
        if (/data-probe=\{\s*$/.test(text.slice(Math.max(0, m.index! - 40), m.index!))) continue;
        const head = m[1];
        const ns = head.split('.')[0];
        if (head.includes('.') && namespaces.has(ns)) found.add(`${file}|${head}`);
      }
    }
    const listed = new Set(DYNAMIC.map((d) => `${d.file}|${d.prefix}`));
    expect([...found].filter((x) => !listed.has(x)).sort()).toEqual([]);
    expect([...listed].filter((x) => !found.has(x)).sort()).toEqual([]);
  });

  // 잡는 결함: 동적 키 접두사에 키가 하나도 없거나, 쓸 수 있는 값 가운데 사전에 없는 것이 있어 그 자리에서 키 이름이 뜬다.
  it('has every value a template key site can produce, in both languages', () => {
    const missing: string[] = [];
    // 설정 검색이 K('...')로 만든 키 목록(PAGE_KEYS)도 같은 사전에 있어야 한다.
    for (const key of Object.values(PAGE_KEYS).flat()) {
      if (!(key in ko)) missing.push(`ko ${key} (PAGE_KEYS)`);
      if (!(key in en)) missing.push(`en ${key} (PAGE_KEYS)`);
    }
    for (const d of DYNAMIC) {
      const keys = [...Object.keys(ko)].filter((k) => k.startsWith(d.prefix));
      if (keys.length === 0) missing.push(`${d.file} ${d.prefix}* (접두사 키 없음)`);
      if (d.values === 'open') continue;
      for (const v of d.values) {
        const key = `${d.prefix}${v}`;
        if (!(key in ko)) missing.push(`ko ${key}`);
        if (!(key in en)) missing.push(`en ${key}`);
      }
    }
    expect(missing).toEqual([]);
  });

  // 잡는 결함: 한쪽 언어에만 키를 더하거나 빠뜨려, 그 언어 화면에서만 키 이름이 뜬다.
  it('keeps ko and en keys identical', () => {
    expect(Object.keys(ko).filter((k) => !(k in en)).sort()).toEqual([]);
    expect(Object.keys(en).filter((k) => !(k in ko)).sort()).toEqual([]);
  });

  // 잡는 결함: 값을 비운 키가 그 언어 화면에 빈 칸으로 뜬다. 두 사전을 각각 본다(한쪽이 채워졌다고 다른 쪽을 가리지 않는다).
  it('has no empty value in ko or in en', () => {
    const empty = [
      ...Object.keys(ko).filter((k) => ko[k].trim() === '').map((k) => `ko ${k}`),
      ...Object.keys(en).filter((k) => en[k].trim() === '').map((k) => `en ${k}`),
    ];
    expect(empty.sort()).toEqual([]);
  });

  // 잡는 결함: 더 안 쓰는 키가 쌓여 다음 사람이 살아 있는 문구로 오해한다(예: 이미 지운 기능의 문구).
  it('has no key that no source file refers to', () => {
    const text = sourceFiles()
      .map((f) => readFileSync(f, 'utf8'))
      .join('\n');
    const quoted = new Set([...text.matchAll(/(['"`])([A-Za-z0-9_.\-]+)\1/g)].map((m) => m[2]));
    // 'git.step.${x}'처럼 접두사로 부르는 키는 접두사가 살아 있으면 쓰인 것으로 본다.
    const prefixes = DYNAMIC.map((d) => d.prefix);
    const unused = Object.keys(ko).filter((k) => !quoted.has(k) && !prefixes.some((p) => k.startsWith(p))).sort();
    expect(unused).toEqual([]);
  });

  // 잡는 결함: 번역할 문구가 영문 그대로 ko 사전에 들어가 한국어 화면에 영어가 섞인다. 의도한 영문 이름은 목록과 정확히 맞아야 한다.
  it('keeps English in ko only where the list says so', () => {
    const identicalEnglish = Object.keys(ko)
      .filter((k) => ko[k] === en[k] && /[A-Za-z]{3,}/.test(ko[k]) && !/[가-힣]/.test(ko[k]))
      .sort();
    expect(identicalEnglish).toEqual([...ENGLISH_KEPT_IN_KO].sort());
  });
});

/** 영문 그대로 두는 ko 값. GitHub·VS Code 확장의 영어 이름과 목업 06 표기다(목업 11 ledger 380행도 같다). 값이 바뀌면 여기도 바꾼다. */
const ENGLISH_KEPT_IN_KO = [
  'git.section.graph',
  'github.head.refresh',
  'github.section.pullRequests',
  'github.section.issues',
  'github.group.waiting',
  'github.group.created',
  'github.group.open',
  'github.group.mine',
  'github.group.createdIssues',
  'github.pr.description',
  'github.pr.checkout',
  'github.issue.start',
  'github.guide.loginCmd',
  'pr.status.open',
  'pr.status.closed',
  'pr.status.merged',
  'pr.status.draft',
  'pr.comment.placeholder',
  'pr.comment.send',
  'pr.side.reviewers',
  'pr.side.labels',
  'pr.side.files',
  'pr.reviewer.pending',
  'pr.reviewer.approved',
  'pr.reviewer.changes-requested',
  'pr.reviewer.commented',
  'pr.reviewer.dismissed',
  'pr.btn.checkout',
  'pr.btn.review',
  'pr.btn.merge',
  'pr.method.merge',
  'pr.method.squash',
  'pr.method.rebase',
  'pr.review.placeholder',
  'pr.review.comment',
  'pr.review.requestChanges',
  'pr.review.approve',
  'settings.group.agentbridge',
  'settings.language.en',
  'settings.section.agentbridge',
  'settings.row.agentbridgeLicense.desc',
  'shell.right.git',
  'shell.right.github',
];

// 문구 사전과 코드가 어긋나지 않는지 본다: 코드가 부르는 키가 사전에 있는지, ko·en 짝이 맞는지, 아무도 안 쓰는 키가 남았는지,
// ko에 영문 그대로 남은 값이 의도한 목록(GitHub·VS Code 확장 이름, 목업 06 표기)과 같은지.
import { readdirSync, readFileSync, statSync } from 'node:fs';
import { join, dirname } from 'node:path';
import { fileURLToPath } from 'node:url';
import { describe, expect, it } from 'vitest';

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

describe('문구 사전과 코드', () => {
  const { ko, en } = dictionaries();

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

  // 잡는 결함: 한쪽 언어에만 키를 더하거나 값을 비워 둬, 그 언어 화면에서만 키 이름이나 빈 칸이 뜬다.
  it('keeps ko and en keys identical with no empty values', () => {
    expect(Object.keys(ko).filter((k) => !(k in en)).sort()).toEqual([]);
    expect(Object.keys(en).filter((k) => !(k in ko)).sort()).toEqual([]);
    const empty = [...Object.keys(ko), ...Object.keys(en)].filter((k) => (ko[k] ?? en[k]).trim() === '');
    expect(empty).toEqual([]);
  });

  // 잡는 결함: 더 안 쓰는 키가 쌓여 다음 사람이 살아 있는 문구로 오해한다(예: 이미 지운 기능의 문구).
  it('has no key that no source file refers to', () => {
    const text = sourceFiles()
      .map((f) => readFileSync(f, 'utf8'))
      .join('\n');
    const quoted = new Set([...text.matchAll(/(['"`])([A-Za-z0-9_.\-]+)\1/g)].map((m) => m[2]));
    // 'git.step.${x}'처럼 접두사로 부르는 키는 접두사가 살아 있으면 쓰인 것으로 본다.
    const prefixes = [...text.matchAll(/(['"`])([A-Za-z0-9_.\-]+\.)\$\{/g)].map((m) => m[2]);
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

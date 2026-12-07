// gc-tree markdown.ts 이식(MIT). profiles 모델 + 한국어 slug로 변경.
// 문서 포맷: # 제목 / ## Summary / [## Tags] / ## Details.
// 옛 문서에 남은 `## Index Entries` 절은 읽지 않는다(0.11.0) — 다시 쓸 때 빠진다.
import { GLOBAL_CATEGORIES } from './shared/global';
import type { ProposalScope } from './shared/global';

// gc-tree 원본 slugify는 [^a-z0-9]+ → 한글이 통째로 사라짐. 한국어 코퍼스라 한글 보존.
export function slugify(value: string): string {
  const s = String(value || '')
    .trim()
    .toLowerCase()
    .replace(/[^a-z0-9가-힣]+/g, '-')
    .replace(/-+/g, '-')
    .replace(/^-|-$/g, '');
  return s || 'doc';
}

function normalizeBody(raw: string, title: string): string {
  let s = raw.trim();
  const titleLine = `# ${title.trim()}`;
  if (s.startsWith(titleLine)) s = s.slice(titleLine.length).trimStart();
  if (s.startsWith('## Summary')) {
    const next = s.match(/\n(?=## )/);
    s = next ? s.slice(next.index!).trimStart() : '';
  }
  return s;
}

export function renderDocMarkdown(doc: {
  title: string;
  summary: string;
  body: string;
  tags?: string[];
}): string {
  const summary = String(doc.summary || '').trim();
  if (!summary) throw new Error('summary is required for every durable doc');
  const body = normalizeBody(String(doc.body || ''), doc.title);
  return [
    `# ${doc.title.trim()}`,
    '',
    '## Summary',
    '',
    summary,
    '',
    ...(doc.tags && doc.tags.length > 0 ? ['## Tags', '', ...doc.tags.map((t) => `- ${t}`), ''] : []),
    '## Details',
    '',
    body || '(no details yet)',
    '',
  ].join('\n');
}

export function extractTitle(markdown: string): string {
  return String(markdown || '').match(/^#\s+(.+)$/m)?.[1]?.trim() || '';
}
export function extractSummary(markdown: string): string {
  return String(markdown || '').match(/## Summary\s+([\s\S]*?)(?:\n## |$)/)?.[1]?.trim() || '';
}

// 기억 목차 (0.11.0 spec/01 §4). 세션 시작 훅이 이 목차의 경로를 주고, 모델이 목차를 읽어
// 본문을 열지 정한다. 그래서 항목마다 식별자·제목·한 줄 요약만 싣고 본문은 싣지 않는다.
const INDEX_CATEGORY_LABELS: Record<string, string> = {
  role: 'Role', repos: 'Repos', domain: 'Domain', workflows: 'Workflows',
  conventions: 'Conventions', infra: 'Infra', verification: 'Verification', general: 'General',
};
const INDEX_CATEGORY_ORDER: string[] = [...GLOBAL_CATEGORIES, 'general'];

function categoryRank(category: string): number {
  const i = INDEX_CATEGORY_ORDER.indexOf(category);
  return i === -1 ? INDEX_CATEGORY_ORDER.length : i;
}

function oneLine(value: string): string {
  return String(value || '').replace(/\s+/g, ' ').trim();
}

export function renderMemoryIndex(input: {
  scope: ProposalScope;
  docs: Array<{ category: string; slug: string; title: string; summary: string; tags?: string[] }>;
}): string {
  const lines = [`# Memory index — ${input.scope}`, '', 'Read an entry\'s body with `memory read <id>`.', ''];
  if (input.docs.length === 0) {
    lines.push('(no entries yet)', '');
    return lines.join('\n');
  }
  const entry = (d: { category: string; slug: string; title: string; summary: string }): string => {
    const title = oneLine(d.title) || d.slug;
    const summary = oneLine(d.summary);
    return `- ${d.category}/${d.slug} — ${title}${summary ? `: ${summary}` : ''}`;
  };
  const byId = (a: { category: string; slug: string }, b: { category: string; slug: string }): number =>
    `${a.category}/${a.slug}`.localeCompare(`${b.category}/${b.slug}`);

  const pinned = input.docs.filter((d) => (d.tags ?? []).includes('pinned')).sort(byId);
  if (pinned.length > 0) lines.push('## Pinned', '', ...pinned.map(entry), '');

  const rest = input.docs.filter((d) => !(d.tags ?? []).includes('pinned'));
  const categories = [...new Set(rest.map((d) => d.category))].sort(
    (a, b) => categoryRank(a) - categoryRank(b) || a.localeCompare(b),
  );
  for (const category of categories) {
    const docs = rest.filter((d) => d.category === category).sort(byId);
    lines.push(`## ${INDEX_CATEGORY_LABELS[category] ?? category}`, '', ...docs.map(entry), '');
  }
  return lines.join('\n');
}

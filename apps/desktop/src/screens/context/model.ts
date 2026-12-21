// 컨텍스트 화면의 표시 계산(spec/02 6.5절). 그리기는 ContextScreen.tsx가 하고, 여기서는 요약 문서의 마크다운과 스냅샷 목록만 만든다.
import type { Ir, IrFileStatus, IrSnapshotEntry, IrTestStatus } from '@agentbridge/ui/protocol';

/** 요약 문서의 소제목과 상태 글자. 화면이 i18n에서 받아 넘긴다. */
export interface SummaryLabels {
  decisions: string;
  pending: string;
  files: string;
  commands: string;
  tests: string;
  blockers: string;
  nextStep: string;
  exit: string;
  fileStatus: Record<IrFileStatus, string>;
  testStatus: Record<IrTestStatus, string>;
}

const MD_SPECIAL = /[\\`*_{}[\]()#+\-.!|<>~]/g;

/** 한 줄로 만들고 마크다운 기호를 이스케이프한다. IR의 글은 서식이 되지 않고 글자로 남는다. */
export function escapeMd(text: string): string {
  return text.replace(/\s+/g, ' ').trim().replace(MD_SPECIAL, '\\$&');
}

/** 경로·명령처럼 코드 칸에 넣을 글. 코드 칸 안에서는 이스케이프가 안 되므로 백틱만 바꾼다. */
function code(text: string): string {
  return `\`${text.replace(/\s+/g, ' ').trim().replace(/`/g, "'")}\``;
}

/** 두 줄을 한 문단 안 줄바꿈으로 잇는다(마크다운 강제 줄바꿈 두 칸 공백). */
const BREAK = '  \n  ';

/**
 * IR을 요약 문서 한 장의 마크다운으로 옮긴다. 목표는 맨 위 문단이고, 결정 · 남은 일 · 파일 · 명령 · 시험 절은
 * 항목이 있을 때만 나온다(spec/02 6.5절 •2.1).
 */
export function irToMarkdown(ir: Ir, l: SummaryLabels): string {
  const parts: string[] = [];
  const goal = escapeMd(ir.intent.goal);
  if (goal) parts.push(goal);
  const section = (title: string, lines: string[]) => {
    if (lines.length === 0) return;
    parts.push(`## ${title} ${lines.length}\n\n${lines.join('\n')}`);
  };

  section(
    l.decisions,
    ir.decisions.map((d) => {
      const head = `- **${escapeMd(d.topic)}** — ${escapeMd(d.choice)}`;
      return d.rationale ? `${head}${BREAK}${escapeMd(d.rationale)}` : head;
    }),
  );
  section(
    l.pending,
    ir.pending.map((p) => {
      const lines = [`- ${escapeMd(p.task)}`];
      if (p.blockers?.length) lines.push(`${BREAK}${l.blockers}: ${escapeMd(p.blockers.join(', '))}`);
      if (p.nextStep) lines.push(`${BREAK}${l.nextStep}: ${escapeMd(p.nextStep)}`);
      return lines.join('');
    }),
  );
  section(
    l.files,
    ir.files.map((f) => `- ${code(f.path)} — ${l.fileStatus[f.status] ?? f.status}${f.summary ? ` — ${escapeMd(f.summary)}` : ''}`),
  );
  section(
    l.commands,
    ir.commands.map((c) => {
      const exit = c.exitCode === undefined ? '' : ` — ${l.exit} ${c.exitCode}`;
      return `- ${code(c.cmd)}${exit}${c.summary ? ` — ${escapeMd(c.summary)}` : ''}`;
    }),
  );
  section(
    l.tests,
    ir.tests.map((t) => {
      const head = `- ${escapeMd(t.name)} — ${l.testStatus[t.status] ?? t.status}`;
      return t.failureSummary ? `${head}${BREAK}${escapeMd(t.failureSummary)}` : head;
    }),
  );
  return parts.join('\n\n');
}

/**
 * 스냅샷 목록. IR이 없어 최신 스냅샷의 IR을 대신 보일 때(`irSource: 'snapshot'`)는 그 스냅샷을 목록에서 뺀다(익스텐션과 같다).
 */
export function olderSnapshots(ctx: { irSource: string; snapshots: IrSnapshotEntry[] }): IrSnapshotEntry[] {
  return ctx.irSource === 'snapshot' ? ctx.snapshots.slice(1) : ctx.snapshots;
}

/**
 * 화면에 보일 스냅샷 목록: `olderSnapshots`에 더해, 열라고 지정된 스냅샷(검색 결과 등)이 최신이라 목록에서 빠졌어도 그 하나는
 * 목록에 되살린다 — 지정된 문서는 중복 숨김과 별개로 찾아 연다.
 */
export function shownSnapshots(ctx: { irSource: string; snapshots: IrSnapshotEntry[] }, target?: string): IrSnapshotEntry[] {
  const older = olderSnapshots(ctx);
  return target !== undefined && ctx.snapshots.some((s) => s.name === target) && !older.some((s) => s.name === target)
    ? ctx.snapshots
    : older;
}

/** 시각 글. 오늘이면 시·분, 그 밖이면 월-일 시:분. 알 수 없는 값은 그대로 둔다. */
export function formatWhen(iso: string, now: Date = new Date()): string {
  const d = new Date(iso);
  if (Number.isNaN(d.getTime())) return iso;
  const pad = (n: number) => String(n).padStart(2, '0');
  const hm = `${pad(d.getHours())}:${pad(d.getMinutes())}`;
  if (d.toDateString() === now.toDateString()) return hm;
  return `${pad(d.getMonth() + 1)}-${pad(d.getDate())} ${hm}`;
}

// 세션 목록이 그릴 행을 만든다. 순수 함수라 vscode도 웹뷰도 모른다.
//
// 트리를 웹뷰로 옮기면서 접기·부모 집계·순서를 우리가 쥐게 됐다. 판정은 전부 여기 두고
// 웹뷰는 받은 행을 그리기만 한다 — 웹뷰 스크립트는 tsc가 안 보기 때문이다.

import type { SessionActivity } from '@ergane/ui/protocol';
import type { CliKind } from '../shared/types';
import {
  aggregateActivity,
  below,
  iconKey,
  sessionTree,
  visibleActivity,
  type RowKind,
  type SessionEntry,
  type SessionNode,
} from './sessionTreeModel';

export interface SessionRowView {
  sessionId: string;
  kind: RowKind;
  name: string;
  model: CliKind;
  /** media/dots/ 아래 파일명. 웹뷰가 그대로 img src로 쓴다. */
  iconKey: string;
  timeAgo: string;
  /** 메인 0, 메인의 서브 1, 오케스트레이터의 서브 2. */
  depth: number;
  hasChildren: boolean;
  collapsed: boolean;
  closed: boolean;
  pinned: boolean;
  /** 고정할 수 있는 메인 세션. 부모가 사라진 서브는 메인 행이어도 고정할 수 없다. */
  canPin: boolean;
}

export interface SessionRowsInput {
  sessions: SessionEntry[];
  activityOf(sessionId: string): SessionActivity;
  collapsed: ReadonlySet<string>;
  /** core 설정 `experimental.coordinator`. 꺼져 있으면 고정 메뉴를 두지 않는다(spec/02 2.2절). */
  canPin: boolean;
  now: number;
  timeLabels?: RelativeTimeLabels;
}

export function buildSessionRows(input: SessionRowsInput): SessionRowView[] {
  const { sessions, activityOf, collapsed, canPin, now, timeLabels } = input;

  // 닫힌 세션에는 상태가 없다. 집계보다 먼저 잘라야 닫힌 자식이 부모를 물들이지 않는다.
  const visible = (s: SessionEntry): SessionActivity =>
    visibleActivity(s.active, activityOf(s.sessionId));

  const out: SessionRowView[] = [];
  const add = (node: SessionNode, depth: number): void => {
    const s = node.session;
    const activity = aggregateActivity(visible(s), below(node).map(visible));
    out.push({
      sessionId: s.sessionId,
      kind: depth === 0 ? 'session' : 'subsession',
      name: s.name,
      model: s.model,
      iconKey: iconKey(s.model, !s.active, activity),
      timeAgo: timeAgo(s.lastActiveAt, now, timeLabels),
      depth,
      hasChildren: node.subs.length > 0,
      collapsed: collapsed.has(s.sessionId),
      closed: !s.active,
      pinned: !!s.pinnedAt,
      canPin: canPin && !s.parentSessionId,
    });
    if (!collapsed.has(s.sessionId)) for (const sub of node.subs) add(sub, depth + 1);
  };
  // 고정한 메인이 먼저 고정한 것부터 맨 위에 온다(spec/02 2.2절).
  const tree = sessionTree(sessions);
  const pinned = tree.filter((n) => n.session.pinnedAt);
  pinned.sort((a, b) => a.session.pinnedAt!.localeCompare(b.session.pinnedAt!));
  for (const root of [...pinned, ...tree.filter((n) => !n.session.pinnedAt)]) add(root, 0);
  return out;
}

// 접기 손잡이 자리를 비워 둘지. 펼칠 것이 하나도 없으면 목록 전체가 왼쪽에 붙는다.
//
// 행마다 따로 정하지 않는 이유는 왼쪽 끝이 들쭉날쭉해지기 때문이다. 서브가 있는 세션과 없는
// 세션이 섞이면 같은 단계인데 이름 시작점이 달라진다. 그래서 목록 단위로 정한다 — 서브가
// 하나도 없는 흔한 경우에 24px을 돌려받고, 있을 때는 줄이 맞는다.
export function needsTwistColumn(rows: SessionRowView[]): boolean {
  return rows.some((r) => r.hasChildren);
}

/** 상대 시각 문구. 각 값의 {0}은 수치 자리다. 기본값은 영문이고, 호스트가 번역본을 넘긴다. */
export interface RelativeTimeLabels {
  now: string;
  minutes: string;
  hours: string;
  days: string;
}

export const ENGLISH_RELATIVE_TIME: RelativeTimeLabels = {
  now: 'just now',
  minutes: '{0} min ago',
  hours: '{0} h ago',
  days: '{0} d ago',
};

/** 호스트의 번역 함수로 상대 시각 문구를 만든다. */
export function relativeTimeLabels(t: (message: string) => string): RelativeTimeLabels {
  return {
    now: t('just now'),
    minutes: t('{0} min ago'),
    hours: t('{0} h ago'),
    days: t('{0} d ago'),
  };
}

function fill(template: string, n: number): string {
  return template.split('{0}').join(String(n));
}

export function timeAgo(iso: string, now: number, labels: RelativeTimeLabels = ENGLISH_RELATIVE_TIME): string {
  const mins = Math.floor((now - Date.parse(iso)) / 60_000);
  if (mins < 1) return labels.now;
  if (mins < 60) return fill(labels.minutes, mins);
  const hours = Math.floor(mins / 60);
  if (hours < 24) return fill(labels.hours, hours);
  return fill(labels.days, Math.floor(hours / 24));
}

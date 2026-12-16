// 사용량 줄이 그릴 것(spec/02 5.1절). 순수 함수다. 판정 규칙은 익스텐션 usageViewModel과 같다.
import type { Harness, UsageSnapshot } from '@agentbridge/ui/protocol';

const ORDER: readonly Harness[] = ['claude', 'codex', 'agy'];
/** 줄 폭이 이보다 좁으면 숫자를 고리 아래쪽에 겹친다. */
export const NARROW_BELOW_PX = 265;
/** 잔량이 이보다 적으면 숫자만 경고색. */
export const WARN_BELOW_PERCENT = 15;
/** 잔량이 0보다 크면 채움을 이만큼(비율)은 그린다. */
export const MIN_FILL = 0.04;

export interface Meter {
  harness: Harness;
  /** 0~1, 반올림 전 잔량에서. 0보다 크면 MIN_FILL 이상. */
  fill: number;
  /** 정수로 반올림한 잔량. 모르면 null(대시). */
  percent: number | null;
  warn: boolean;
  dim: boolean;
  tooltip: { session: number | null; weekly: number | null; resetsInMs: number | null };
}

const remaining = (used: number) => Math.min(100, Math.max(0, 100 - used));

export function meter(s: UsageSnapshot, now: number): Meter {
  const ok = s.status === 'ok';
  const session = ok ? s.windows.find((w) => w.id === 'session') : undefined;
  const weekly = ok ? s.windows.find((w) => w.id === 'weekly') : undefined;
  // 5시간 한도가 없으면 주간 잔량을 보인다.
  const shown = session ?? weekly;
  const left = shown ? remaining(shown.usedPercent) : null;
  return {
    harness: s.cli,
    fill: left === null || left <= 0 ? 0 : Math.max(MIN_FILL, left / 100),
    percent: left === null ? null : Math.round(left),
    warn: left !== null && left < WARN_BELOW_PERCENT,
    dim: left === null,
    tooltip: {
      session: session ? remaining(session.usedPercent) : null,
      weekly: weekly ? remaining(weekly.usedPercent) : null,
      resetsInMs: shown?.resetsAt == null ? null : Math.max(0, shown.resetsAt - now),
    },
  };
}

/** 자격증명이 있는 하니스만(core가 준 것만), Claude·Codex·Antigravity 순. 비면 줄을 숨긴다. */
export function meters(snapshots: readonly UsageSnapshot[], now: number): Meter[] {
  return ORDER.flatMap((h) => {
    const s = snapshots.find((x) => x.cli === h);
    return s ? [meter(s, now)] : [];
  });
}

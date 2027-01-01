// 왼쪽 패널의 계산(spec/02 2.1·5.1·6.1절)과 알림 중복 막기(spec/03 5.5절).
import { describe, expect, it } from 'vitest';
import type { NoticeEvent, SessionListItem, UsageSnapshot } from '@ergane/ui/protocol';
import { NoticeSeen, planNotice } from './notices';
import { MAIN_LIMIT, buildRows, subsBelow, toEntries } from './sessionRows';
import { meter } from './usageModel';

const item = (n: number, extra: Partial<SessionListItem> = {}): SessionListItem => ({
  sessionId: `s${n}`,
  model: 'claude',
  modelSessionId: null,
  createdAt: `2026-12-${String(10 + n).padStart(2, '0')}T00:00:00Z`,
  closedAt: null,
  running: true,
  activity: 'idle',
  cwd: '/ws',
  viewers: 0,
  ...extra,
});

describe('session rows', () => {
  // 잡는 결함: 메인 세션이 6개를 넘어도 다 보이거나 '더 보기'가 없다. 서브가 메인 줄로 섞이거나, 닫힌 서브의 지난 상태가
  // 메인 줄을 물들인다. 부모가 목록에 없는 서브가 사라진다. 오케스트레이터의 서브가 목록이나 삭제 확인에서 빠지거나 그 상태가
  // 메인 줄에 반영되지 않는다.
  it('shows six mains with more, keeps subs under their parent, and drops activity of closed sessions', () => {
    const items = [
      ...Array.from({ length: MAIN_LIMIT + 1 }, (_, i) => item(i + 1)),
      item(20, { parentSessionId: 's7', activity: 'running' }),
      item(21, { parentSessionId: 's7', activity: 'unknown', closedAt: '2026-12-30T00:00:00Z' }),
      item(22, { parentSessionId: 'elsewhere' }),
      item(23, { parentSessionId: 's20', activity: 'failed' }),
    ];
    const entries = toEntries(items);

    const first = buildRows(entries, false, new Map());
    expect(first.filter((r) => r.type === 'main')).toHaveLength(MAIN_LIMIT);
    expect(first.at(-1)).toEqual({ type: 'more' });

    const all = buildRows(entries, true, new Map([['s7', 0], ['s20', 0]]));
    expect(all.some((r) => r.type === 'more')).toBe(false);
    const ids = all.map((r) => (r.type === 'more' ? 'more' : `${r.type}:${r.entry.sessionId}`));
    expect(ids).toContain('main:s22');
    const parent = all.find((r) => r.type === 'main' && r.entry.sessionId === 's7');
    expect(parent).toMatchObject({ subCount: 2, activity: 'failed' });
    const at = ids.indexOf('main:s7');
    expect(ids.slice(at + 1, at + 4)).toEqual(['sub:s20', 'sub:s23', 'sub:s21']);
    expect(all.slice(at + 1, at + 4)).toMatchObject([{ depth: 1, subCount: 1, activity: 'failed' }, { depth: 2 }, { depth: 1 }]);
    expect(subsBelow(entries, 's7').map((e) => e.sessionId)).toEqual(['s20', 's23', 's21']);
  });

  // 잡는 결함: 서브가 끝없이 늘어난다. 6개 밖의 작업 중·조용함·확인 전 끝남·실패 서브, 자기 서브가 일하는 오케스트레이터, 보고 있는
  // 탭의 서브가 가려진다(닫힌 서브의 지난 상태로는 남지 않는다). 보이는 줄의 차례가 바뀐다. '더 보기'가 늘 보이는 줄에 10을 써
  // 버려 덜 보이거나, 오케스트레이터의 목록이 메인의 목록과 같이 늘어난다.
  it('shows six subs and ten more per step, keeping the active and the viewed ones', () => {
    // 최근 대화 순이라 s30, s29, …, s11(서브 20개) 차례다. s12는 닫혀 있어 맨 뒤로 간다.
    const active: Record<number, Partial<SessionListItem>> = {
      22: { activity: 'running' },
      20: { activity: 'unknown' },
      18: { activity: 'done' },
      16: { activity: 'failed' },
      12: { activity: 'running', closedAt: '2026-12-30T00:00:00Z' },
    };
    const entries = toEntries([
      item(1),
      ...Array.from({ length: 20 }, (_, i) => item(i + 11, { parentSessionId: 's1', ...active[i + 11] })),
      // 쉬는 중인 오케스트레이터 s14 아래에 서브 7개, 그중 s31만 일한다.
      ...Array.from({ length: 7 }, (_, i) => item(i + 31, { parentSessionId: 's14', activity: i === 0 ? 'running' : 'idle' })),
    ]);
    const ids = (extra: number, viewed = '') =>
      buildRows(entries, false, new Map([['s1', extra], ['s14', 0]]), (id) => id === viewed).map((r) =>
        r.type === 'more' ? `more:${r.parent}` : r.entry.sessionId,
      );
    const orchestrator = ['s14', 's37', 's36', 's35', 's34', 's33', 's32', 's31'];
    const first = ['s1', 's30', 's29', 's28', 's27', 's26', 's25', 's22', 's20', 's18', 's16', ...orchestrator, 'more:s1'];
    expect(ids(0)).toEqual(first);
    expect(ids(0, 's13')).toEqual([...first.slice(0, -1), 's13', 'more:s1']);
    // 가려진 것은 s24 s23 s21 s19 s17 s15 s13 s11 s12 아홉이라 한 번 더 보면 모두 나온다.
    expect(ids(10)).not.toContain('more:s1');
    expect(ids(10)).toHaveLength(1 + 20 + 7);
  });
});

const snapshot = (windows: UsageSnapshot['windows'], status: UsageSnapshot['status'] = 'ok'): UsageSnapshot => ({
  cli: 'claude',
  planName: null,
  windows,
  fetchedAt: 0,
  status,
});

describe('pinned sessions', () => {
  // 잡는 결함: 오래된 고정 세션이 6개 밖으로 밀려 숨거나, 고정이 다른 세션의 자리를 차지한다. 나중에 고정한 것이 먼저 오거나 닫으면
  // 자리가 바뀐다.
  it('stay on top in pin order without using up the six', () => {
    const entries = toEntries([
      ...Array.from({ length: MAIN_LIMIT + 1 }, (_, i) => item(i + 5)),
      item(1, { pinnedAt: '2026-12-28T01:00:00Z', closedAt: '2026-12-28T03:00:00Z' }),
      item(2, { pinnedAt: '2026-12-28T02:00:00Z' }),
    ]);
    const rows = buildRows(entries, false, new Map());
    expect(rows.slice(0, 2).map((r) => r.type !== 'more' && r.entry.sessionId)).toEqual(['s1', 's2']);
    expect(rows).toHaveLength(2 + MAIN_LIMIT + 1);
    expect(rows.at(-1)).toEqual({ type: 'more' });
  });
});

describe('usage meter', () => {
  // 잡는 결함: 15% 경계에서 경고색이 틀린다(14는 경고, 15는 아님). 숫자를 반올림하지 않거나 채움까지 반올림해 0.4%가 빈 고리가 된다.
  // 5시간 한도가 없는 구독에서 아무것도 안 보인다. 조회 실패가 0%로 보인다.
  it('rounds the number, keeps a minimum fill, warns below 15 and falls back to weekly', () => {
    expect(meter(snapshot([{ id: 'session', usedPercent: 86, resetsAt: null }]), 0)).toMatchObject({ percent: 14, warn: true });
    expect(meter(snapshot([{ id: 'session', usedPercent: 85, resetsAt: null }]), 0)).toMatchObject({ percent: 15, warn: false });
    const tiny = meter(snapshot([{ id: 'session', usedPercent: 99.6, resetsAt: null }]), 0);
    expect(tiny.percent).toBe(0);
    expect(tiny.fill).toBeGreaterThan(0);
    expect(meter(snapshot([{ id: 'weekly', usedPercent: 40, resetsAt: 5000 }]), 1000)).toMatchObject({
      percent: 60,
      tooltip: { session: null, weekly: 60, resetsInMs: 4000 },
    });
    expect(meter(snapshot([], 'unavailable'), 0)).toMatchObject({ percent: null, dim: true, fill: 0 });
  });
});

describe('notices', () => {
  const notice = (noticeId: string): NoticeEvent => ({ noticeId, kind: 'codex-hooks-trust', message: 'm' });

  // 잡는 결함: 같은 알림이 화면에 두 번 뜨거나, core가 바뀌어 번호를 처음부터 다시 세면 새 알림이 이미 본 것으로 묻힌다.
  // '다시 보지 않기'로 끈 종류가 다시 뜬다.
  it('shows a notice once per connection and never for muted kinds', () => {
    const seen = new NoticeSeen();
    expect(planNotice(notice('notice-1'), 1, seen, [])).not.toBeNull();
    expect(planNotice(notice('notice-1'), 1, seen, [])).toBeNull();
    expect(planNotice(notice('notice-1'), 2, seen, [])).not.toBeNull();
    expect(planNotice(notice('notice-2'), 2, seen, ['codex-hooks-trust'])).toBeNull();
  });

  // 잡는 결함: 영어 화면의 알림에 core의 국문이 그대로 뜨거나, 실패 이유 자리에 문구 이름(@…)이 뜬다.
  it('says a core notice, its reason and its buttons in the display language', () => {
    const plan = planNotice(
      {
        ...notice('notice-3'),
        kind: 'hook-failed',
        message: 'codex 훅 설치에 실패했다: 깨진 설정의 백업이 있다',
        text: { code: 'hook.install-failed', args: { harness: 'codex', reason: '@hook.backup-exists', path: '/h/a.bak' } },
        actions: [{ id: 'reinstall', label: '다시 설치' }],
      },
      1,
      new NoticeSeen(),
      [],
    );
    expect(plan?.message).toBe('Couldn’t install the Codex hook: A backup of the damaged settings file already exists: /h/a.bak');
    expect(plan?.actions).toEqual([{ id: 'reinstall', label: 'Reinstall' }]);
  });
});

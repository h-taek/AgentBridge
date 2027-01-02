// GitHub 패널 몸: 묶음별 목록, PR 줄 누르기·펼치기·바뀐 파일, Checkout 막기, Start Working on Issue, 안내 문구, 다시 읽는 때.
// github 백엔드·오버레이·git 막는 판정·core는 가짜다.
import { render } from 'solid-js/web';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { AppError } from '../../invoke';
import type { Overview, PrItem, IssueItem } from './api';

const api = vi.hoisted(() => ({
  githubOverview: vi.fn(),
  githubGroup: vi.fn(),
  githubPrFiles: vi.fn(),
  githubIssue: vi.fn(),
  githubPrCheckout: vi.fn(async () => undefined),
}));
const guard = vi.hoisted(() => vi.fn());
const toast = vi.hoisted(() => vi.fn(async () => null));
vi.mock('./api', async (original) => ({ ...(await original<typeof import('./api')>()), ...api }));

// 묶음 끝 표시는 스크롤해 보이면 읽는다(IntersectionObserver). 시험에서는 그 '보임'을 손으로 낸다.
const seen = new Map<Element, (entries: { isIntersecting: boolean }[]) => void>();
const reach = (el: Element) => seen.get(el)!([{ isIntersecting: true }]);
beforeEach(() => {
  seen.clear();
  vi.stubGlobal(
    'IntersectionObserver',
    class {
      constructor(private cb: (entries: { isIntersecting: boolean }[]) => void) {}
      observe(el: Element) {
        seen.set(el, this.cb);
      }
      unobserve(el: Element) {
        seen.delete(el);
      }
      disconnect() {}
    },
  );
});
afterEach(() => vi.unstubAllGlobals());
vi.mock('../git/guard', () => ({ confirmSwitch: guard }));
const gitStatus = vi.hoisted(() => vi.fn());
vi.mock('../git/api', async (original) => ({ ...(await original<typeof import('../git/api')>()), gitStatus }));
vi.mock('../../overlays', () => ({ toast, openMenu: async () => null, openPopover: () => () => {}, confirm: async () => null }));
vi.mock('../../core/client', () => ({
  conn: () => ({ epoch: 1, state: 'ready' }),
  setWorkspaces: async (paths: string[]) => ({ workspaces: paths.map((path) => ({ path, workspaceId: `id:${path}` })) }),
  request: async () => [],
  on: () => () => {},
  onReady: () => () => {},
  onWorkspaces: () => () => {},
}));
vi.mock('../../app_store/api', () => ({ readAppSettings: async () => ({}), readWindowState: async () => null, writeWindowState: async () => {} }));

const flush = async () => {
  for (let i = 0; i < 8; i++) await new Promise((r) => setTimeout(r, 0));
};
const pr = (number: number, over: Partial<PrItem> = {}): PrItem => ({
  number,
  title: `PR ${number}`,
  checks: 'none',
  draft: false,
  headRef: `b${number}`,
  author: 'a',
  ...over,
});
const issue = (number: number, labels: string[] = []): IssueItem => ({
  number,
  title: `Issue ${number}`,
  labels: labels.map((name) => ({ name, color: 'ededed' })),
});
const overview = (over: Partial<Overview> = {}): Overview => ({
  repo: { host: 'github.com', owner: 'octo', name: 'demo' },
  viewer: 'octocat',
  root: '/ws',
  waiting: [pr(14, { checks: 'passed' })],
  created: [pr(15, { checks: 'pending' }), pr(13, { checks: 'failed' })],
  open: [pr(14, { checks: 'passed' }), pr(99), pr(98), pr(97)],
  mine: [issue(21, ['bug'])],
  createdIssues: [issue(30), issue(31)],
  more: { waiting: false, created: false, open: false, mine: false, createdIssues: false },
  ...over,
});

async function mount(first: Overview | Error = overview(), cwd = '/ws') {
  vi.resetModules();
  if (first instanceof Error) api.githubOverview.mockRejectedValue(first);
  else api.githubOverview.mockResolvedValue(first);
  const store = await import('../../state/store');
  const { GithubBody } = await import('./Panel');
  store.openWorkspace('/ws');
  await flush();
  const root = document.createElement('div');
  document.body.appendChild(root);
  const dispose = render(() => <GithubBody workspacePath="/ws" cwd={cwd} />, root);
  await flush();
  const q = <T extends HTMLElement = HTMLElement>(sel: string) => root.querySelector<T>(sel);
  const qa = (sel: string) => [...root.querySelectorAll<HTMLElement>(sel)];
  const tabs = (kind: string) =>
    store.state.workspaces.flatMap((w) => Object.values(w.groups).flatMap((g) => g.tabs.filter((t) => t.kind === kind).map((t) => t.data)));
  return { root, q, qa, store, tabs, dispose };
}

const rowNumbers = (rows: HTMLElement[]) => rows.map((r) => Number(r.dataset.number));

beforeEach(() => {
  for (const f of Object.values(api)) f.mockClear();
  guard.mockReset();
  toast.mockClear();
  api.githubPrFiles.mockResolvedValue([]);
});
afterEach(() => {
  vi.restoreAllMocks();
  document.body.innerHTML = '';
});

/** 외부 도구(gh)가 낸 글을 실은 백엔드 오류. */
const external = (detail: string) => Object.assign(new AppError('io', detail), { text: { code: 'detail', args: { detail } } });

describe('GitHub panel body', () => {
  // 잡는 결함: 묶음 이름·순서가 확장과 다르거나, 묶음마다 엉뚱한 목록이 걸린다(내가 만든 것 ↔ 열린 전부). 처음 접힘 상태도 목업 06과 같다.
  it('shows the five groups in order with their own lists, open as in the mockup', async () => {
    const m = await mount();
    expect(m.q('[data-probe="github.repo"]')!.textContent).toBe('octo/demo');
    const groups = m.qa('[data-probe="github.group"]');
    expect(groups.map((g) => g.dataset.group)).toEqual(['waiting', 'created', 'open', 'mine', 'createdIssues']);
    expect(groups.map((g) => g.textContent)).toEqual([
      'Waiting for my review1',
      'Created by me2',
      'All open4',
      'My issues1',
      'Created issues2',
    ]);
    expect(m.qa('[data-probe="github.section"]').map((s) => s.textContent)).toEqual(['Pull requests', 'Issues']);
    // 펼쳐진 묶음: Waiting · Created · My Issues. All Open · Created Issues는 접혀 있다.
    expect(rowNumbers(m.qa('[data-probe="github.pr.row"]'))).toEqual([14, 15, 13]);
    expect(rowNumbers(m.qa('[data-probe="github.issue.row"]'))).toEqual([21]);
    m.qa('[data-probe="github.group"]')[2].click();
    await flush();
    expect(rowNumbers(m.qa('[data-probe="github.pr.row"]'))).toEqual([14, 15, 13, 14, 99, 98, 97]);
    m.dispose();
  });

  // 잡는 결함: 읽지 못한 검사 응답이 '검사 없음'(표식 없음)으로 보여 실패한 PR이 멀쩡해 보인다.
  it('marks PRs whose checks could not be read instead of hiding the mark', async () => {
    const m = await mount(overview({ waiting: [pr(1, { checks: 'unreadable' }), pr(2)], created: [] }));
    const marks = m.qa('[data-probe="github.pr.row"]').map((r) => r.querySelector<HTMLElement>('[data-probe="github.pr.checks"]')?.dataset.state ?? null);
    expect(marks).toEqual(['unreadable', null]);
    m.dispose();
  });

  const full = Array.from({ length: 100 }, (_, i) => pr(1000 + i));
  const flags = (over: Partial<Overview['more']>): Overview['more'] => ({ waiting: false, created: false, open: false, mine: false, createdIssues: false, ...over });

  // 잡는 결함: 묶음이 100건에서 조용히 잘려 더 있는 PR이 안 보이거나, 정확히 100건뿐인 묶음에 헛된 '더 보기'가 뜬다. 단추는 백엔드가
  // 알려 준 '실제로 더 있음'으로만 보이고, 누르면 그 묶음만 100건 더 크게(저장소 고정과 함께) 읽는다. 새로고침도 키운 한도로 읽는다.
  it('shows Load more only where the backend says there is more, reads that group 100 further and keeps the limit on refresh', async () => {
    const m = await mount(overview({ waiting: full, created: Array.from({ length: 100 }, (_, i) => pr(3000 + i)), more: flags({ waiting: true }) }));
    const more = () => m.qa('[data-probe="github.more"]');
    expect(more()).toHaveLength(1);
    expect(more()[0].closest('.gb')!.previousElementSibling!.getAttribute('data-group')).toBe('waiting');

    api.githubGroup.mockResolvedValue({ items: [...full, ...Array.from({ length: 30 }, (_, i) => pr(2000 + i))], more: false });
    reach(more()[0]);
    await flush();
    expect(api.githubGroup).toHaveBeenCalledWith('/ws', 'waiting', 200, 'octo/demo');
    expect(m.qa('[data-probe="github.pr.row"]').filter((r) => Number(r.dataset.number) >= 2000 && Number(r.dataset.number) < 3000)).toHaveLength(30);
    expect(more()).toHaveLength(0);

    api.githubOverview.mockClear();
    m.q('[data-probe="github.refresh"]')!.click();
    await flush();
    expect(api.githubOverview).toHaveBeenCalledWith('/ws', expect.objectContaining({ waiting: 200, created: 100 }));
    m.dispose();
  });

  // 잡는 결함: 상한(1000건)에 닿았는데 '더 보기'가 계속 떠 같은 1000건만 다시 읽거나, 더 있다는 사실을 알리지 못한다.
  it('stops growing at the cap and says there is more beyond it', async () => {
    const m = await mount(overview({ waiting: full, more: flags({ waiting: true }) }));
    api.githubGroup.mockImplementation(async (_c: string, _g: string, limit: number) => ({ items: full, more: true, limit }));
    for (let i = 0; i < 9; i++) {
      reach(m.q('[data-probe="github.more"]')!);
      await flush();
    }
    expect(api.githubGroup).toHaveBeenLastCalledWith('/ws', 'waiting', 1000, 'octo/demo');
    expect(m.q('[data-probe="github.more"]')).toBeNull();
    expect(m.q('[data-probe="github.limit"]')!.textContent).toBe('Showing the first 1000. View the rest on GitHub.');
    m.dispose();
  });

  // 잡는 결함: 더 보기와 새로고침의 응답이 엇갈려 도착해 느린 옛 응답이 더 큰 목록을 줄이거나, 한도와 목록이 서로 다른 값이 된다.
  it('keeps the newer result when Load more and a refresh answer out of order', async () => {
    const deferred = <T,>() => {
      let resolve!: (v: T) => void;
      const promise = new Promise<T>((r) => (resolve = r));
      return { promise, resolve };
    };
    const grown = [...full, ...Array.from({ length: 30 }, (_, i) => pr(2000 + i))];
    const waitingRows = (m: Awaited<ReturnType<typeof mount>>) =>
      m.qa('[data-probe="github.pr.row"]').filter((r) => Number(r.dataset.number) >= 1000).length;

    // A. 새로고침이 먼저 시작하고, 더 보기가 먼저 끝난 뒤 느린 새로고침 응답이 온다 → 더 큰 목록이 남는다.
    const a = await mount(overview({ waiting: full, more: flags({ waiting: true }) }));
    const slowRefresh = deferred<Overview>();
    api.githubOverview.mockReturnValueOnce(slowRefresh.promise);
    a.q('[data-probe="github.refresh"]')!.click();
    api.githubGroup.mockResolvedValueOnce({ items: grown, more: false });
    reach(a.qa('[data-probe="github.more"]')[0]);
    await flush();
    expect(waitingRows(a)).toBe(130);
    slowRefresh.resolve(overview({ waiting: full, more: flags({ waiting: true }) }));
    await flush();
    expect(waitingRows(a)).toBe(130);
    expect(a.qa('[data-probe="github.more"]')).toHaveLength(0);
    a.dispose();

    // B. 더 보기가 먼저 시작하고, 새로고침이 먼저 끝난 뒤 느린 더 보기 응답이 온다 → 새로고침 결과가 남고 한도는 어긋나지 않는다.
    const b = await mount(overview({ waiting: full, more: flags({ waiting: true }) }));
    const slowMore = deferred<{ items: PrItem[]; more: boolean }>();
    api.githubGroup.mockReturnValueOnce(slowMore.promise);
    reach(b.qa('[data-probe="github.more"]')[0]);
    api.githubOverview.mockResolvedValueOnce(overview({ waiting: [...full], more: flags({ waiting: true }) }));
    b.q('[data-probe="github.refresh"]')!.click();
    await flush();
    slowMore.resolve({ items: grown, more: false });
    await flush();
    expect(waitingRows(b)).toBe(100);
    expect(b.qa('[data-probe="github.more"]')).toHaveLength(1);
    api.githubOverview.mockClear();
    b.q('[data-probe="github.refresh"]')!.click();
    await flush();
    expect(api.githubOverview).toHaveBeenCalledWith('/ws', expect.objectContaining({ waiting: 100 }));
    b.dispose();
  });

  // 잡는 결함: '더 보기' 중에 폴더의 origin이 바뀌었는데 옛 저장소 목록 뒤에 새 저장소의 항목이 이어 붙는다.
  it('re-reads the whole panel when the repo changed under Load more', async () => {
    const m = await mount(overview({ waiting: full, more: flags({ waiting: true }) }));
    api.githubGroup.mockRejectedValueOnce(new AppError('invalid', 'x', { reason: 'repo-changed', expected: 'octo/demo', actual: 'fork/demo' }));
    api.githubOverview.mockResolvedValue(overview({ repo: { host: 'github.com', owner: 'fork', name: 'demo' }, waiting: [pr(7)] }));
    reach(m.qa('[data-probe="github.more"]')[0]);
    await flush();
    expect(m.q('[data-probe="github.repo"]')!.textContent).toBe('fork/demo');
    expect(m.qa('[data-probe="github.pr.row"]').map((r) => r.dataset.number)).toContain('7');
    expect(m.qa('[data-probe="github.more"]')).toHaveLength(0);
    m.dispose();
  });

  // 잡는 결함: 더 보기로 늘어난 PR을 펼쳐 놨는데, 더 일찍 시작한 새로고침의 늦은 응답(늘어나기 전 목록)이 와서 그 PR의 바뀐 파일을 지운다.
  it('keeps the files of a PR that Load more added when an older refresh answers late', async () => {
    const m = await mount(overview({ waiting: full, more: flags({ waiting: true }) }));
    const slow: { resolve: (v: Overview) => void } = { resolve: () => undefined };
    api.githubOverview.mockReturnValueOnce(new Promise<Overview>((r) => (slow.resolve = r)));
    m.q('[data-probe="github.refresh"]')!.click();
    api.githubGroup.mockResolvedValueOnce({ items: [...full, pr(2005)], more: false });
    reach(m.qa('[data-probe="github.more"]')[0]);
    await flush();
    api.githubPrFiles.mockResolvedValue([{ path: 'a.rs', status: 'M', additions: 1, deletions: 0 }]);
    m.qa('[data-probe="github.pr.row"]')
      .find((r) => r.dataset.number === '2005')!
      .querySelector<HTMLElement>('[data-probe="github.pr.toggle"]')!
      .click();
    await flush();
    expect(m.qa('[data-probe="github.pr.file"]')).toHaveLength(1);
    api.githubPrFiles.mockClear();
    slow.resolve(overview({ waiting: full, more: flags({ waiting: true }) }));
    await flush();
    expect(m.qa('[data-probe="github.pr.file"]')).toHaveLength(1);
    expect(api.githubPrFiles).toHaveBeenCalledWith('/ws', 2005, 'octo/demo'); // 지우지 않고 새로 읽었다
    m.dispose();
  });

  // 잡는 결함: 저장소가 바뀐 새로고침이 끝났는데, 그 사이 시작한 더 보기가 맡은 묶음에 앞 저장소의 목록이 남아 새 저장소 이름 밑에 보인다.
  it('drops the previous repo lists even for a group a Load more took over during the refresh, and ignores its late answer', async () => {
    const m = await mount(overview({ waiting: full, more: flags({ waiting: true }) }));
    const slow: { resolve: (v: Overview) => void } = { resolve: () => undefined };
    api.githubOverview.mockReturnValueOnce(new Promise<Overview>((r) => (slow.resolve = r)));
    m.q('[data-probe="github.refresh"]')!.click();
    let resolveMore!: (v: { items: PrItem[]; more: boolean }) => void;
    api.githubGroup.mockReturnValueOnce(new Promise((r) => (resolveMore = r))); // 더 보기는 새로고침이 끝난 뒤에야 답한다
    reach(m.qa('[data-probe="github.more"]')[0]);
    await flush();
    slow.resolve(overview({ repo: { host: 'github.com', owner: 'fork', name: 'demo' }, waiting: [pr(7)] }));
    await flush();
    expect(m.q('[data-probe="github.repo"]')!.textContent).toBe('fork/demo');
    const numbers = m.qa('[data-probe="github.pr.row"]').map((r) => r.dataset.number);
    expect(numbers).toContain('7');
    expect(numbers).not.toContain('1000'); // 앞 저장소의 100건(full)이 남지 않는다
    // 끝나지 않던 앞 저장소의 더 보기가 뒤늦게 답해도 새 저장소의 목록을 덮지 않는다.
    resolveMore({ items: [...full, pr(2000)], more: false });
    await flush();
    const after = m.qa('[data-probe="github.pr.row"]').map((r) => r.dataset.number);
    expect(after).toContain('7');
    expect(after).not.toContain('2000');
    m.dispose();
  });

  // 잡는 결함: 검사 상태 세 가지의 표식이 뒤바뀌거나, 검사가 없는 PR에도 표식이 붙는다.
  it('marks checks passed, pending and failed on PR rows only when there are checks', async () => {
    const m = await mount(overview({ waiting: [pr(1, { checks: 'passed' }), pr(2)], created: [pr(3, { checks: 'pending' }), pr(4, { checks: 'failed' })] }));
    const rows = m.qa('[data-probe="github.pr.row"]');
    const state = (r: HTMLElement) => r.querySelector<HTMLElement>('[data-probe="github.pr.checks"]')?.dataset.state ?? null;
    expect(rows.map(state)).toEqual(['passed', null, 'pending', 'failed']);
    expect(rows[0].querySelector('.ck')!.textContent).toBe('✓');
    m.dispose();
  });

  // 잡는 결함: 줄을 누르면 PR 탭 대신 펼쳐지거나, 펼침 꺾쇠가 탭까지 열거나, 같은 PR 탭이 거듭 열린다. 바뀐 파일을 누르면
  // 그 PR의 diff 탭(source 'pr', 번호 포함)이 열려야 한다.
  it('opens the PR tab on the row, expands with the chevron, and opens PR diff tabs from changed files', async () => {
    api.githubPrFiles.mockResolvedValue([
      { path: 'src/host.rs', status: 'M', additions: 2, deletions: 2 },
      { path: 'src/silence.rs', status: 'A', additions: 10, deletions: 0 },
    ]);
    const m = await mount();
    const row = m.qa('[data-probe="github.pr.row"]')[0];
    row.click();
    row.click();
    await flush();
    expect(m.tabs('pr')).toEqual([{ cwd: '/ws', number: 14, repo: 'octo/demo', title: 'PR 14' }]);
    expect(m.qa('[data-probe="github.pr.sub"]')).toHaveLength(0);

    row.querySelector<HTMLElement>('[data-probe="github.pr.toggle"]')!.click();
    await flush();
    expect(m.tabs('pr')).toHaveLength(1);
    expect(api.githubPrFiles).toHaveBeenCalledWith('/ws', 14, 'octo/demo');
    const sub = m.q('[data-probe="github.pr.sub"]')!;
    expect(sub.querySelector('[data-probe="github.pr.description"]')!.textContent).toBe('Description');
    const files = [...sub.querySelectorAll<HTMLElement>('[data-probe="github.pr.file"]')];
    expect(files.map((f) => f.textContent)).toEqual(['host.rs+2−2M', 'silence.rs+10A']);
    files[1].click();
    await flush();
    expect(m.tabs('diff')).toEqual([{ source: 'pr', cwd: '/ws', path: 'src/silence.rs', number: 14, repo: 'octo/demo' }]);
    m.dispose();
  });

  // 잡는 결함: 작업 중인 세션 때문에 물었는데 취소해도 Checkout이 나가거나, rebase · merge 도중에 옮겨 그 작업이 깨진다.
  it('runs Checkout only after the switch question and never during a rebase or merge', async () => {
    const m = await mount();
    const checkout = () => m.qa('[data-probe="github.pr.checkout"]')[0];
    gitStatus.mockResolvedValue({ operation: 'rebase' });
    checkout().click();
    await flush();
    expect(toast).toHaveBeenCalledWith({ kind: 'warn', message: 'Resolve the conflicts before switching branches.' });
    gitStatus.mockResolvedValue({ operation: null });
    guard.mockResolvedValueOnce(false);
    checkout().click();
    await flush();
    expect(guard).toHaveBeenCalledWith('/ws');
    expect(api.githubPrCheckout).not.toHaveBeenCalled();
    expect(m.tabs('pr')).toEqual([]);

    guard.mockResolvedValueOnce(true);
    checkout().click();
    await flush();
    expect(api.githubPrCheckout).toHaveBeenCalledWith('/ws', 14, 'octo/demo');
    expect(toast).toHaveBeenLastCalledWith({ kind: 'info', message: 'Checked out #14' });

    guard.mockResolvedValueOnce(true);
    api.githubPrCheckout.mockRejectedValueOnce(external('error: pathspec did not match'));
    checkout().click();
    await flush();
    expect(toast).toHaveBeenLastCalledWith({ kind: 'error', message: 'error: pathspec did not match' });
    m.dispose();
  });

  // 잡는 결함: Start Working on Issue가 다른 워크스페이스로 열리거나 입력 칸에 본문이 빠진다.
  it('starts a new session for the issue with number, title and body in the input', async () => {
    api.githubIssue.mockResolvedValue({ number: 21, title: 'Issue 21', body: '재현 순서\n1. 설치' });
    const m = await mount();
    m.q('[data-probe="github.issue.start"]')!.click();
    await flush();
    expect(api.githubIssue).toHaveBeenCalledWith('/ws', 21, 'octo/demo');
    expect(m.store.state.center).toBe('new-session');
    expect(m.store.state.newSessionDraft).toEqual({ workspacePath: '/ws', prompt: '#21 Issue 21\n\n재현 순서\n1. 설치' });
    m.dispose();
  });

  // 잡는 결함: gh 없음·로그인 없음·GitHub 원격 없음이 날 오류 글로 보이거나, 안내가 목록 뒤에 가려진다.
  it('shows a guide instead of the lists for a missing gh, a logged-out gh and a repo without a GitHub remote', async () => {
    const cases: [AppError, string, string][] = [
      [new AppError('tool-missing', 'gh을(를) 찾을 수 없다'), 'no-gh', 'GitHub CLI (gh) not found'],
      [new AppError('invalid', 'x', { reason: 'not-logged-in' }), 'login', 'You aren’t signed in'],
      [new AppError('invalid', 'x', { reason: 'no-github-remote' }), 'no-remote', 'This repository has no GitHub remote'],
    ];
    for (const [error, kind, text] of cases) {
      const m = await mount(error);
      const guide = m.q('[data-probe="github.guide"]')!;
      expect(guide.dataset.kind).toBe(kind);
      expect(guide.textContent).toContain(text);
      expect(m.qa('[data-probe="github.group"]')).toHaveLength(0);
      if (kind === 'login') expect(guide.querySelector('code')!.textContent).toBe('gh auth login');
      m.dispose();
    }
  });

  // 잡는 결함: 일시 오류(네트워크)로 읽기가 한 번 실패하면 이미 읽은 목록까지 사라진다.
  it('keeps the last lists when a refresh fails for an ordinary error', async () => {
    const m = await mount();
    api.githubOverview.mockRejectedValueOnce(external('error connecting to api.github.com'));
    m.q('[data-probe="github.refresh"]')!.click();
    await flush();
    expect(m.q('[data-probe="github.guide"]')!.textContent).toContain('error connecting');
    expect(m.qa('[data-probe="github.group"]')).toHaveLength(5);
    m.dispose();
  });

  // 잡는 결함: 다른 워크스페이스로 바꿨는데 패널이 옛 레포의 목록을 그대로 보인다(열 때만 읽으면 새 폴더는 읽히지 않는다).
  it('reads the other repo when the panel is shown for another workspace folder', async () => {
    vi.resetModules();
    api.githubOverview.mockImplementation(async (cwd: string) =>
      overview({ repo: { host: 'github.com', owner: 'octo', name: cwd === '/a' ? 'alpha' : 'beta' }, waiting: [pr(cwd === '/a' ? 1 : 2)] }),
    );
    // resetModules 뒤라 solid-js도 새로 불러야 컴포넌트와 같은 반응성 인스턴스를 쓴다.
    const { createSignal } = await import('solid-js');
    const { render: renderFresh } = await import('solid-js/web');
    await import('../../state/store');
    const { GithubBody } = await import('./Panel');
    const [cwd, setCwd] = createSignal('/a');
    const root = document.createElement('div');
    document.body.appendChild(root);
    const dispose = renderFresh(() => <GithubBody workspacePath={cwd()} cwd={cwd()} />, root);
    try {
      await flush();
      expect(root.querySelector('[data-probe="github.repo"]')!.textContent).toBe('octo/alpha');
      setCwd('/b');
      await flush();
      expect(api.githubOverview).toHaveBeenLastCalledWith('/b', expect.anything());
      expect(root.querySelector('[data-probe="github.repo"]')!.textContent).toBe('octo/beta');
      expect([...root.querySelectorAll<HTMLElement>('[data-probe="github.pr.row"]')].map((r) => r.dataset.number)).toEqual(['2', '15', '13']);
    } finally {
      dispose();
    }
  });

  // 잡는 결함: 창 초점이 올 때마다 gh를 다섯 번씩 불러 속도 제한에 걸린다. 새로고침 단추는 늘 읽는다.
  it('re-reads on the refresh button always and on window focus only after the quiet time', async () => {
    let now = 1_000_000;
    vi.spyOn(Date, 'now').mockImplementation(() => now);
    const m = await mount();
    expect(api.githubOverview).toHaveBeenCalledTimes(1);
    now += 3_000;
    window.dispatchEvent(new Event('focus'));
    await flush();
    expect(api.githubOverview).toHaveBeenCalledTimes(1);
    now += 8_000;
    window.dispatchEvent(new Event('focus'));
    await flush();
    expect(api.githubOverview).toHaveBeenCalledTimes(2);
    m.q('[data-probe="github.refresh"]')!.click();
    await flush();
    expect(api.githubOverview).toHaveBeenCalledTimes(3);
    m.dispose();
  });
});

describe('GitHub badge', () => {
  // 잡는 결함: 배지가 열린 PR 수가 아닌 다른 묶음을 세거나, 끝까지 읽지 못한 목록을 전부인 것처럼 보이거나, 0인데 배지를 띄운다
  // (spec/02 6.1절).
  it('counts open pull requests, marks a partial list with + and hides zero', async () => {
    vi.resetModules();
    const { openBadge } = await import('./model');
    expect(openBadge(overview())).toBe('4');
    const all = Array.from({ length: 100 }, (_, i) => pr(i + 1));
    expect(openBadge(overview({ open: all, more: { ...overview().more, open: true } }))).toBe('100+');
    expect(openBadge(overview({ open: [] }))).toBe(null);
  });

  // 잡는 결함: GitHub 쪽을 한 번도 열지 않으면 목록을 읽지 않아 배지가 늘 비어 있다. 반대로 배지가 그려질 때마다 gh를 다시 부른다.
  it('reads the list once when the badge first shows, without the panel open', async () => {
    vi.resetModules();
    api.githubOverview.mockResolvedValue(overview());
    const { handleFor, openBadge } = await import('./model');
    const h = handleFor('/ws', '/ws');
    h.ensureRead();
    expect(openBadge(h.view.data)).toBe(null);
    h.ensureRead();
    await flush();
    expect(openBadge(h.view.data)).toBe('4');
    h.ensureRead();
    await flush();
    expect(api.githubOverview).toHaveBeenCalledTimes(1);
  });
});

// PR 탭 몸체: 읽은 내용 그리기, 병합 단추 끄기, Review(본인 PR 제한), 댓글, 병합 확인, 안내. github 백엔드·오버레이·store는 가짜다.
import { createSignal } from 'solid-js';
import { render } from 'solid-js/web';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { AppError } from '../../invoke';
import type { PrDetail } from '../../panels/github/api';

const m = vi.hoisted(() => ({
  api: {
    githubPrDetail: vi.fn(),
    githubPrComment: vi.fn(async () => undefined),
    githubPrReview: vi.fn(async () => undefined),
    githubMergeMethod: vi.fn(async () => 'squash'),
    githubPrMerge: vi.fn(async () => undefined),
  },
  toast: vi.fn(async () => null),
  confirm: vi.fn(async () => 'merge' as string | null),
  popover: null as null | (() => unknown),
  closed: 0,
  checkout: vi.fn(async () => true),
  setTabData: vi.fn(),
  state: { workspaces: [] as unknown[], windows: [] },
}));
vi.mock('../../panels/github/api', () => ({ ...m.api, repoKey: (r: { owner: string; name: string }) => `${r.owner}/${r.name}` }));
vi.mock('../../panels/github/actions', () => ({ checkoutPr: m.checkout, prTabId: (c: string, n: number) => `pr:${c}:${n}` }));
vi.mock('../../overlays', () => ({
  toast: m.toast,
  confirm: m.confirm,
  openPopover: (_a: DOMRect, render: () => unknown) => {
    m.popover = render;
    return () => {
      m.closed++;
    };
  },
}));
vi.mock('../../state/store', () => ({
  state: m.state,
  setTabData: m.setTabData,
  errorText: (e: unknown) => (e instanceof Error ? e.message : String(e)),
}));

const { PrBody } = await import('./Body');

const WS = '/ws';
const detail = (over: Partial<PrDetail> = {}): PrDetail => ({
  repo: { host: 'github.com', owner: 'octo', name: 'demo' },
  viewer: 'octocat',
  root: WS,
  number: 14,
  title: 'pty: 무음 판정을 SilenceWatch로 뺀다',
  state: 'open',
  draft: false,
  url: 'https://github.com/octo/demo/pull/14',
  author: 'h-taek',
  createdAt: '2026-12-01T00:00:00Z',
  body: 'PtyHost가 `Instant`를 들고 있던 것을 뺀다.',
  base: 'develop',
  head: 'feat/pty-silence',
  headSha: 'a'.repeat(40),
  commits: 3,
  additions: 13,
  deletions: 2,
  changedFiles: 3,
  labels: [{ name: 'refactor', color: 'ededed' }],
  reviewers: [{ name: 'octocat', state: 'pending' }],
  checks: 'passed',
  checkItems: [
    { name: 'build', state: 'passed' },
    { name: 'test', state: 'passed' },
  ],
  mergeable: 'mergeable',
  timeline: [
    { id: 'i1', kind: 'inline', author: 'claude-session', createdAt: '2026-12-01T01:00:00Z', body: '순서를 고정하자', path: 'host.rs', line: 21 },
    { id: 'c1', kind: 'comment', author: 'carol', createdAt: '2026-12-01T02:00:00Z', body: '좋아요' },
    { id: 'r1', kind: 'review', author: 'dave', createdAt: '2026-12-01T03:00:00Z', body: '', state: 'approved' },
  ],
  ...over,
});

const flush = async () => {
  for (let i = 0; i < 8; i++) await new Promise((r) => setTimeout(r, 0));
};
let dispose: (() => void) | null = null;

async function mount(first: PrDetail | Error = detail(), initialVisible = true, pinned: string | null = 'octo/demo') {
  if (first instanceof Error) m.api.githubPrDetail.mockRejectedValue(first);
  else m.api.githubPrDetail.mockResolvedValue(first);
  const data = { cwd: WS, number: 14, repo: pinned ?? undefined } as { cwd: string; number: number; repo?: string; title?: string };
  const tab = { id: 'pr:/ws:14', kind: 'pr', title: '#14', data };
  m.state.workspaces = [{ path: WS, groups: { g1: { id: 'g1', tabs: [tab], activeTabId: tab.id } }, focusGroupId: 'g1' }];
  const [visible, setVisible] = createSignal(initialVisible);
  const host = document.createElement('div');
  document.body.append(host);
  dispose = render(() => <PrBody tab={tab} visible={visible()} focused />, host);
  await flush();
  const q = <T extends HTMLElement = HTMLElement>(sel: string) => host.querySelector<T>(sel);
  const qa = (sel: string) => [...host.querySelectorAll<HTMLElement>(sel)];
  return { host, q, qa, setVisible };
}

const btn = (h: { q: (s: string) => HTMLElement | null }, probe: string) => h.q(`[data-probe="${probe}"]`) as HTMLButtonElement;

beforeEach(() => {
  for (const f of [...Object.values(m.api), m.toast, m.confirm, m.checkout, m.setTabData]) f.mockClear();
  m.popover = null;
  m.closed = 0;
  m.confirm.mockResolvedValue('merge');
  m.api.githubMergeMethod.mockResolvedValue('squash');
});
afterEach(() => {
  dispose?.();
  dispose = null;
  document.body.innerHTML = '';
});

/** 외부 도구(gh)가 낸 글을 실은 백엔드 오류. */
const external = (detail: string) => Object.assign(new AppError('io', detail), { text: { code: 'detail', args: { detail } } });

describe('PR tab body', () => {
  // 잡는 결함: 제목·상태·브랜치 방향이 뒤바뀌거나, 코드 줄 댓글·리뷰·댓글이 시간순이 아니거나, 글 없는 승인 리뷰가 사라져 승인을 못 본다.
  it('draws title, status, head → base, body, checks, the timeline in order, and the side column', async () => {
    const h = await mount();
    expect(h.q('[data-probe="pr.title"]')!.textContent).toBe('pty: 무음 판정을 SilenceWatch로 뺀다 #14');
    expect(h.q('[data-probe="pr.status"]')!.textContent).toBe('Open');
    expect(h.q('[data-probe="pr.head"]')!.textContent).toBe('feat/pty-silence');
    expect(h.q('[data-probe="pr.base"]')!.textContent).toBe('develop');
    expect(h.q('[data-probe="pr.meta"]')!.textContent).toContain('3 commits');
    expect(h.q('[data-probe="pr.body"] code')!.textContent).toBe('Instant');
    expect(h.q('[data-probe="pr.checks"]')!.textContent).toBe('All checks have passed · build · test');
    expect(h.qa('[data-probe="pr.entry"]').map((e) => e.dataset.kind)).toEqual(['inline', 'comment', 'review']);
    const inline = h.qa('[data-probe="pr.entry"]')[0];
    expect(inline.textContent).toContain('host.rs line 21');
    expect(h.qa('[data-probe="pr.entry"]')[2].textContent).toContain('Approved');
    expect(h.q('[data-probe="pr.side.reviewers"]')!.textContent).toBe('Reviewersoctocat · Pending');
    expect(h.q('[data-probe="pr.side.labels"]')!.textContent).toBe('Labelsrefactor');
    expect(h.q('[data-probe="pr.side.files"]')!.textContent).toBe('Files changed3 · +13 −2');
    expect(m.setTabData).toHaveBeenCalledWith('pr:/ws:14', { cwd: WS, number: 14, repo: 'octo/demo', title: 'pty: 무음 판정을 SilenceWatch로 뺀다' });
  });

  // 잡는 결함: 검사 실패·충돌 PR에서 병합 단추가 켜지거나, 꺼졌는데 이유가 안 보인다. 그 밖의 PR은 켜져 있어야 한다.
  it('turns Merge Pull Request off with the reason for failed checks and conflicts only', async () => {
    const ok = await mount();
    expect(btn(ok, 'pr.btn.merge').disabled).toBe(false);
    expect(ok.q('[data-probe="pr.merge.reason"]')).toBeNull();
    dispose?.();
    document.body.innerHTML = '';

    const failed = await mount(detail({ checks: 'failed' }));
    expect(btn(failed, 'pr.btn.merge').disabled).toBe(true);
    expect(failed.q('[data-probe="pr.merge.reason"]')!.textContent).toBe('Checks failed.');
    dispose?.();
    document.body.innerHTML = '';

    const conflict = await mount(detail({ mergeable: 'conflicting' }));
    expect(btn(conflict, 'pr.btn.merge').disabled).toBe(true);
    expect(conflict.q('[data-probe="pr.merge.reason"]')!.textContent).toBe('There are merge conflicts.');
    btn(conflict, 'pr.btn.merge').click();
    await flush();
    expect(m.confirm).not.toHaveBeenCalled();
  });

  // 잡는 결함: 확인 창에서 고른 것과 다른 병합 방식으로 합쳐지거나, 취소했는데 합쳐진다.
  it('merges with the method the confirm dialog showed, and not when cancelled', async () => {
    const h = await mount();
    m.confirm.mockResolvedValueOnce('cancel');
    btn(h, 'pr.btn.merge').click();
    await flush();
    expect(m.api.githubPrMerge).not.toHaveBeenCalled();

    btn(h, 'pr.btn.merge').click();
    await flush();
    expect(m.confirm).toHaveBeenLastCalledWith(
      expect.objectContaining({ title: 'Merge pull request #14?', body: 'Merge method: Squash and merge' }),
    );
    expect(m.api.githubPrMerge).toHaveBeenCalledWith(WS, 14, 'squash', 'a'.repeat(40), 'octo/demo');
    expect(m.api.githubMergeMethod).toHaveBeenCalledWith(WS, 'octo/demo');
    expect(m.toast).toHaveBeenLastCalledWith({ kind: 'info', message: 'Merged pull request #14.' });
    // 합친 뒤 다시 읽는다.
    expect(m.api.githubPrDetail).toHaveBeenCalledTimes(2);
  });

  // 잡는 결함: 본인 PR에서 Approve·Request Changes가 켜져 GitHub가 거절한다(자기 PR 승인 불가). 남의 PR에서는 셋 다 쓸 수 있다.
  it('limits Review to Comment on your own PR and sends the chosen kind with the text', async () => {
    const open = async (d: PrDetail) => {
      const h = await mount(d);
      btn(h, 'pr.btn.review').click();
      const box = document.createElement('div');
      document.body.append(box);
      const off = render(() => m.popover!() as never, box);
      const get = (p: string) => box.querySelector<HTMLButtonElement>(`[data-probe="${p}"]`)!;
      const input = box.querySelector<HTMLTextAreaElement>('[data-probe="pr.review.input"]')!;
      return { get, input, off };
    };
    const type = (input: HTMLTextAreaElement, text: string) => {
      input.value = text;
      input.dispatchEvent(new Event('input', { bubbles: true }));
    };

    const own = await open(detail({ author: 'octocat', viewer: 'octocat' }));
    type(own.input, '확인했다');
    await flush();
    expect(own.get('pr.review.comment').disabled).toBe(false);
    expect(own.get('pr.review.approve').disabled).toBe(true);
    expect(own.get('pr.review.requestChanges').disabled).toBe(true);
    expect(own.get('pr.review.approve').title).toBe('You can’t use this on your own pull request.');
    own.get('pr.review.comment').click();
    await flush();
    expect(m.api.githubPrReview).toHaveBeenCalledWith(WS, 14, 'comment', '확인했다', 'octo/demo');
    own.off();
    dispose?.();
    document.body.innerHTML = '';

    const other = await open(detail());
    expect(other.get('pr.review.comment').disabled).toBe(true); // 글이 없으면 Comment는 못 보낸다
    expect(other.get('pr.review.requestChanges').disabled).toBe(true);
    expect(other.get('pr.review.approve').disabled).toBe(false); // 승인은 글 없이도 된다
    other.get('pr.review.approve').click();
    await flush();
    expect(m.api.githubPrReview).toHaveBeenLastCalledWith(WS, 14, 'approve', '', 'octo/demo');
    expect(m.toast).toHaveBeenLastCalledWith({ kind: 'info', message: 'Review submitted.' });
    other.off();
  });

  // 잡는 결함: 댓글이 비었는데 보내지거나, 보낸 뒤 칸이 안 비워져 같은 글을 두 번 보내고, 목록이 안 갱신된다. 실패하면 글을 남긴다.
  it('sends the reply, clears the box and re-reads; a failed send keeps the text', async () => {
    const h = await mount();
    const input = h.q<HTMLTextAreaElement>('[data-probe="pr.reply.input"]')!;
    expect(btn(h, 'pr.reply.send').disabled).toBe(true);
    input.value = '  고쳤다  ';
    input.dispatchEvent(new Event('input', { bubbles: true }));
    await flush();
    btn(h, 'pr.reply.send').click();
    await flush();
    expect(m.api.githubPrComment).toHaveBeenCalledWith(WS, 14, '고쳤다', 'octo/demo');
    expect(input.value).toBe('');
    expect(m.api.githubPrDetail).toHaveBeenCalledTimes(2);

    m.api.githubPrComment.mockRejectedValueOnce(external('GraphQL: rate limited'));
    input.value = '다시';
    input.dispatchEvent(new Event('input', { bubbles: true }));
    await flush();
    btn(h, 'pr.reply.send').click();
    await flush();
    expect(input.value).toBe('다시');
    expect(m.toast).toHaveBeenLastCalledWith({ kind: 'error', message: 'GraphQL: rate limited' });
  });

  // 잡는 결함: gh 없음·로그인 없음이 PR 탭에서 날 오류로 보이거나, 일시 오류에 다시 시도할 길이 없다.
  it('shows the guide for a missing gh and a logged-out gh, and a retry for ordinary errors', async () => {
    const noGh = await mount(new AppError('tool-missing', 'gh을(를) 찾을 수 없다'));
    expect(noGh.q('[data-probe="pr.guide"]')!.dataset.kind).toBe('no-gh');
    expect(noGh.q('[data-probe="pr.retry"]')).toBeNull();
    dispose?.();
    document.body.innerHTML = '';

    const login = await mount(new AppError('invalid', 'x', { reason: 'not-logged-in' }));
    expect(login.q('[data-probe="pr.guide"] code')!.textContent).toBe('gh auth login');
    dispose?.();
    document.body.innerHTML = '';

    const net = await mount(external('error connecting to api.github.com'));
    expect(net.q('[data-probe="pr.guide"]')!.textContent).toContain('error connecting');
    m.api.githubPrDetail.mockResolvedValue(detail());
    btn(net, 'pr.retry').click();
    await flush();
    expect(net.q('[data-probe="pr.title"]')).not.toBeNull();
  });

  // 잡는 결함: 가려진 탭이 창 초점마다 gh를 부르고, 탭을 다시 골라도 옛 내용이 그대로다.
  it('re-reads on window focus and when re-selected, only while visible', async () => {
    const h = await mount();
    expect(m.api.githubPrDetail).toHaveBeenCalledTimes(1);
    window.dispatchEvent(new Event('focus'));
    await flush();
    expect(m.api.githubPrDetail).toHaveBeenCalledTimes(2);
    h.setVisible(false);
    await flush();
    window.dispatchEvent(new Event('focus'));
    await flush();
    expect(m.api.githubPrDetail).toHaveBeenCalledTimes(2);
    h.setVisible(true);
    await flush();
    expect(m.api.githubPrDetail).toHaveBeenCalledTimes(3);
  });

  it('runs Checkout in the tab folder through the shared guard', async () => {
    const h = await mount();
    btn(h, 'pr.btn.checkout').click();
    await flush();
    expect(m.checkout).toHaveBeenCalledWith(WS, WS, 14, 'octo/demo');
  });

  // 잡는 결함: 저장소를 모르는 탭이 영영 고정되지 않아 나중에 origin이 바뀌어도 다른 저장소로 쓴다. 처음 읽은 저장소로 고정한다.
  it('pins a tab that did not know its repo to the repo of the first read, and reads with the pin afterwards', async () => {
    const h = await mount(detail(), true, null);
    expect(m.api.githubPrDetail).toHaveBeenLastCalledWith(WS, 14, undefined);
    expect(m.setTabData).toHaveBeenCalledWith('pr:/ws:14', expect.objectContaining({ repo: 'octo/demo' }));
    h.setVisible(false);
  });

  // 잡는 결함: 검사 결과를 못 읽었는데 PR 탭이 '검사 없음'처럼 보이고 Merge가 켜진다.
  it('turns Merge off and says so when the checks could not be read', async () => {
    const h = await mount(detail({ checks: 'unreadable', checkItems: [] }));
    expect(btn(h, 'pr.btn.merge').disabled).toBe(true);
    expect(h.q('[data-probe="pr.merge.reason"]')!.textContent).toBe('Couldn’t load checks.');
    expect(h.q('[data-probe="pr.checks"]')!.textContent).toBe('Couldn’t load checks');
  });

  // 잡는 결함: origin이 바뀐 탭에서 읽기 오류가 '다시 시도'만 보여, 같은 오류를 되풀이한다. 바뀐 저장소를 알리고 다시 시도는 없다.
  it('tells that the repo changed and offers no retry', async () => {
    const h = await mount(new AppError('invalid', 'x', { reason: 'repo-changed', expected: 'octo/demo', actual: 'fork/demo' }));
    const guide = h.q('[data-probe="pr.guide"]')!;
    expect(guide.dataset.kind).toBe('repo-changed');
    expect(guide.textContent).toContain('octo/demo');
    expect(guide.textContent).toContain('fork/demo');
    expect(h.q('[data-probe="pr.retry"]')).toBeNull();
  });

  // 잡는 결함: 확인 창이 떠 있는 동안 올라온 새 커밋까지 병합된다 — 병합은 사용자가 본 커밋(화면에 읽힌 head)에 묶여야 한다.
  it('merges only the head commit the page showed when the confirm dialog opened', async () => {
    const h = await mount(detail({ headSha: 'b'.repeat(40) }));
    m.api.githubPrDetail.mockResolvedValue(detail({ headSha: 'c'.repeat(40) })); // 확인 중에 다시 읽어도 처음 본 커밋이다
    m.confirm.mockImplementationOnce(async () => {
      window.dispatchEvent(new Event('focus'));
      await flush();
      return 'merge';
    });
    btn(h, 'pr.btn.merge').click();
    await flush();
    await flush();
    expect(m.api.githubPrMerge).toHaveBeenCalledWith(WS, 14, 'squash', 'b'.repeat(40), 'octo/demo');
  });

  // 잡는 결함: PR 탭을 닫거나 다른 탭으로 옮겨도 Review 팝오버가 남아 이전 PR로 Approve·Request Changes가 나간다.
  it('closes the Review popover with its tab and refuses to submit afterwards', async () => {
    const h = await mount(detail());
    btn(h, 'pr.btn.review').click();
    const box = document.createElement('div');
    document.body.append(box);
    const off = render(() => m.popover!() as never, box);
    const approve = box.querySelector<HTMLButtonElement>('[data-probe="pr.review.approve"]')!;
    // 다른 탭으로 옮김: 팝오버를 닫고, 남은 화면에서 눌러도 보내지 않는다.
    h.setVisible(false);
    await flush();
    expect(m.closed).toBe(1);
    approve.click();
    await flush();
    expect(m.api.githubPrReview).not.toHaveBeenCalled();
    off();
    h.setVisible(true);
    await flush();

    // 탭을 닫음(⌘W): 팝오버를 닫는다.
    btn(h, 'pr.btn.review').click();
    expect(m.closed).toBe(1);
    dispose?.();
    dispose = null;
    expect(m.closed).toBe(2);
  });
});

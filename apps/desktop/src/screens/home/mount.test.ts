// 공용 보드(packages/ui)의 격자 배치와 동작. 보드 그리기는 DOM이 필요해 packages/ui의 node 시험이 못 본다.
// jsdom에 없는 것(ResizeObserver·matchMedia·캔버스·elementFromPoint)은 가짜로 채운다. 칸 크기는 jsdom이 못 재므로 직접 준다.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { mountBoard, type BoardCardData, type BoardData, type BoardMount, type BoardPost } from '@ergane/ui/board';
import { HOME_LAYOUT } from './model';

// 캐릭터 배율 4: 카드 160, 간격 16, 바깥 여백 10 → 가로 2·10+5·160+4·16 = 884, 세로 16+4·176−16+12 = 716.
const BASE_W = 884;
const BASE_H = 716;

const card = (id: string, over: Partial<BoardCardData> = {}): BoardCardData => ({
  sessionId: id,
  name: id,
  model: 'claude',
  activity: 'idle',
  closed: false,
  hidden: false,
  timeAgo: '1m',
  ...over,
});
const data = (cards: BoardCardData[]): BoardData => ({
  windows: [{ workspaceId: 'w1', title: 'repo', cards }],
  cardSize: 'medium',
  hideHint: 'hint',
});

let el: HTMLDivElement;
let posts: BoardPost[];
let mounted: BoardMount | undefined;

function size(w: number, h: number): void {
  Object.defineProperty(el, 'clientWidth', { configurable: true, value: w });
  Object.defineProperty(el, 'clientHeight', { configurable: true, value: h });
}
function mount(w = 1440, h = 900): BoardMount {
  size(w, h);
  mounted = mountBoard(el, { post: (m) => posts.push(m), layout: HOME_LAYOUT });
  return mounted;
}
const cards = (): HTMLElement[] => [...el.querySelectorAll<HTMLElement>('.card')];
const zoomOf = (): number => Number(/scale\(([\d.]+)\)/.exec(el.querySelector<HTMLElement>('.board-canvas')!.style.transform)![1]);
const px = (v: string): number => parseFloat(v);

beforeEach(() => {
  el = document.createElement('div');
  document.body.append(el);
  posts = [];
  class RO {
    observe() {}
    disconnect() {}
  }
  vi.stubGlobal('ResizeObserver', RO);
  vi.stubGlobal('CSS', { escape: (s: string) => s });
  vi.stubGlobal('matchMedia', () => ({ matches: true, addEventListener() {}, removeEventListener() {} }));
  vi.spyOn(HTMLCanvasElement.prototype, 'getContext').mockReturnValue(null);
  el.scrollBy = vi.fn();
});
afterEach(() => {
  mounted?.dispose();
  mounted = undefined;
  el.remove();
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

describe('홈 보드 격자 배치', () => {
  it('창 크기가 달라도 열은 늘 5이고 판 전체가 같은 비율로 커지고 줄어든다', () => {
    const b = mount(1440, 900);
    b.update(data(['a', 'b', 'c', 'd', 'e', 'f', 'g'].map((id) => card(id))));
    const lefts = (): number[] => [...new Set(cards().map((c) => px(c.style.left)))].sort((x, y) => x - y);
    // 가로가 아니라 높이가 모자란 창 — 높이에 맞춘다.
    expect(lefts()).toEqual([10, 186, 362, 538, 714]);
    expect(zoomOf()).toBeCloseTo(900 / BASE_H, 5);

    size(2 * BASE_W, 2 * BASE_H);
    b.update(data(['a', 'b', 'c', 'd', 'e', 'f', 'g'].map((id) => card(id))));
    expect(lefts()).toEqual([10, 186, 362, 538, 714]); // 판 안의 자리는 그대로, 보이는 크기만 바뀐다
    expect(zoomOf()).toBeCloseTo(2, 5);
  });

  it('카드가 많아 판이 4줄을 넘으면 칸보다 길어져 아래로 스크롤하고, 적으면 한 화면에 든다', () => {
    const b = mount(1440, 900);
    b.update(data(['a', 'b', 'c'].map((id) => card(id))));
    const sizer = el.querySelector<HTMLElement>('.board-sizer')!;
    expect(px(sizer.style.height)).toBeLessThanOrEqual(900 + 0.5);

    b.update(data(Array.from({ length: 25 }, (_, i) => card(`c${i}`))));
    expect(px(sizer.style.height)).toBeGreaterThan(900);
    // 판 폭은 칸에 맞춘 비율로 가운데에 놓인다
    expect(px(sizer.style.width)).toBeCloseTo(BASE_W * zoomOf(), 3);
  });
});

describe('홈 보드 동작', () => {
  it('판 데이터를 그대로 그린다: 숨기지 않은 카드는 이름·probe를 달고 숨긴 카드는 숨김 칸 수로만 나온다', () => {
    const b = mount();
    b.update(data([card('a', { name: '첫째' }), card('b', { hidden: true }), card('c', { name: '셋째' })]));
    expect(cards().map((c) => c.querySelector('.name')!.textContent)).toEqual(['첫째', '셋째']);
    expect(cards().every((c) => c.dataset.probe === 'home.card')).toBe(true);
    expect(el.querySelector('.zone .count')!.textContent).toBe('1');
    expect(el.querySelector('.zone')!.getAttribute('title')).toBe('hint');
  });

  it('카드를 누르면 열기를 알리고, Shift+클릭은 고르기만 한다', () => {
    const b = mount();
    b.update(data([card('a'), card('b')]));
    posts.length = 0;
    const [a, bb] = cards();
    bb.dispatchEvent(new MouseEvent('click', { bubbles: true, shiftKey: true }));
    expect(posts).toEqual([]);
    expect(bb.classList.contains('selected')).toBe(true);
    a.dispatchEvent(new MouseEvent('click', { bubbles: true }));
    expect(posts).toEqual([{ type: 'open', workspaceId: 'w1', sessionId: 'a' }]);
    expect(bb.classList.contains('selected')).toBe(false);
  });

  it('카드를 숨김 칸으로 끌어 놓으면 숨기기를 알리고 끌던 복사본을 치운다', () => {
    const b = mount();
    // 원격 워크스페이스의 id에는 '/'가 있다(spec/03 14.1절). 그런 카드도 끌어 숨길 수 있어야 한다.
    const workspaceId = 'ssh://mini:w1';
    const remote = data([card('a'), card('b')]);
    remote.windows[0].workspaceId = workspaceId;
    b.update(remote);
    posts.length = 0;
    const zone = el.querySelector<HTMLElement>('.zone')!;
    document.elementFromPoint = () => zone;
    const a = cards()[0];
    a.dispatchEvent(new MouseEvent('pointerdown', { bubbles: true, button: 0, clientX: 5, clientY: 5 }));
    window.dispatchEvent(new MouseEvent('pointermove', { clientX: 200, clientY: 200 }));
    expect(el.querySelector('.card.ghost')).not.toBeNull();
    window.dispatchEvent(new MouseEvent('pointerup', { clientX: 200, clientY: 200 }));
    expect(posts).toEqual([{ type: 'hide', hidden: true, cards: [{ workspaceId, sessionId: 'a' }] }]);
    expect(el.querySelector('.card.ghost')).toBeNull();
    expect(el.classList.contains('dragging')).toBe(false);
  });

  it('끌던 도중 dispose해도 복사본과 끌기 표시가 남지 않는다', () => {
    const b = mount();
    b.update(data([card('a'), card('b')]));
    document.elementFromPoint = () => null;
    cards()[0].dispatchEvent(new MouseEvent('pointerdown', { bubbles: true, button: 0, clientX: 5, clientY: 5 }));
    window.dispatchEvent(new MouseEvent('pointermove', { clientX: 200, clientY: 200 }));
    expect(el.querySelector('.card.ghost')).not.toBeNull();
    b.dispose();
    mounted = undefined;
    expect(el.children.length).toBe(0);
    expect(el.classList.contains('board-view') || el.classList.contains('dragging')).toBe(false);
  });
});

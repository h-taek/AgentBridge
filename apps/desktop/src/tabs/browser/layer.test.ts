// 탭 웹뷰 자리 구멍과 흐림 판 조각(spec/03 데스크톱 절). 기대값은 손으로 구한 좌표다.
import { describe, expect, it, vi } from 'vitest';

const invoke = vi.fn(async (_cmd: string, _args?: unknown) => undefined);
const platform = vi.hoisted(() => ({ os: 'macos' }));
vi.mock('@tauri-apps/api/core', () => ({ invoke }));
vi.mock('../../overlays', () => ({ overlayOpen: () => false }));
vi.mock('@ergane/ui/platform', async (original) => ({
  ...await original<typeof import('@ergane/ui/platform')>(),
  get hostOs() { return platform.os; },
}));

const { clearHole, glassPieces, holePath, setHole } = await import('./layer');

describe('holePath', () => {
  // 잡는 결함: 가운데 면(.stage)의 구멍을 창 좌표 그대로 그려 웹뷰와 어긋난 자리가 뚫리거나(웹뷰 일부가 앱 바탕에 덮인다), 상자 밖
  // 구멍까지 넣는다. 구멍은 상자 왼쪽 위 기준이고 아래 두 모서리만 둥글다(웹뷰가 그렇다).
  it('cuts holes relative to the box and leaves boxes without a hole alone', () => {
    const hole = { x: 300, y: 140, width: 400, height: 200, radius: 10 };
    expect(holePath({ x: 260, y: 100, width: 1000, height: 800 }, [hole])).toBe(
      "path(evenodd, 'M0 0H1000V800H0Z M40 40H440V230A10 10 0 0 1 430 240H50A10 10 0 0 1 40 230Z')",
    );
    expect(holePath({ x: 0, y: 0, width: 200, height: 100 }, [hole])).toBe('none');
  });

  // 잡는 결함: 분할 카드에서 웹 페이지가 오른쪽 아래 닫기 꼬리(✕) 자리까지 덮는다. 기대값은 shell.css의 꼬리 치수(카드 끝에서 30 × 26,
  // 이음 모서리 10 · 9)로 손으로 구했다.
  it('leaves the split card close tail out of the hole', () => {
    const hole = { x: 0, y: 0, width: 400, height: 200, radius: 9, tail: true };
    expect(holePath({ x: 0, y: 0, width: 500, height: 300 }, [hole])).toBe(
      "path(evenodd, 'M0 0H500V300H0Z M0 0H400V164A10 10 0 0 1 390 174H379A9 9 0 0 0 370 183V190A10 10 0 0 1 360 200H9A9 9 0 0 1 0 191Z')",
    );
  });
});

describe('glassPieces', () => {
  // 잡는 결함: 흐림 판을 면 전체 크기로 깔아 웹뷰 밖(앱 바탕 위)까지 어둡게 하거나, 웹뷰 가장자리에서 잘린 조각의 모서리까지 둥글려
  // 판과 면 사이에 틈이 보인다. 잘린 조각은 면 자신의 모서리만 둥글린다.
  it('clips the face to the webview and rounds only the face corners', () => {
    const hole = { x: 300, y: 100, width: 600, height: 500, radius: 10 };
    const face = { x: 200, y: 150, width: 400, height: 300 };
    expect(glassPieces(face, 12, [hole])).toEqual([{ x: 300, y: 150, width: 300, height: 300, radius: 12, corners: 2 | 8 }]);
    expect(glassPieces({ x: 950, y: 150, width: 100, height: 50 }, 12, [hole])).toEqual([]);
  });
});

describe('layer report', () => {
  // 잡는 결함: 백엔드가 보이는 탭 자리(구멍)를 모르거나, 탭이 숨은 뒤에도 앞 자리를 들고 있다. 그러면 네이티브로 숨지 않고 남은 탭
  // 웹뷰가 앱 화면 아래에서 그 자리의 파일 끌기 · 클릭을 가로챈다(놓을 자리 표시가 없고 놓아도 튕겨 나온다). 기대값 출처: layer.rs의
  // 판정 — 구멍 안에서만 탭 웹뷰로 넘긴다.
  it('reports the shown tab rects and then an empty list once the tab hides', async () => {
    const frames: FrameRequestCallback[] = [];
    vi.stubGlobal('requestAnimationFrame', (cb: FrameRequestCallback) => frames.push(cb));
    const flush = () => frames.splice(0).forEach((cb) => cb(0));
    const lastHoles = () => (invoke.mock.calls.filter((c) => c[0] === 'browser_layer_set').at(-1)?.[1] as { holes?: unknown } | undefined)?.holes;

    setHole(window, 't1', { x: 10, y: 40, width: 300, height: 200, radius: 8 });
    flush();
    expect(lastHoles()).toEqual([[10, 40, 300, 200]]);
    clearHole('t1');
    flush();
    expect(lastHoles()).toEqual([]);
    vi.unstubAllGlobals();
  });

  it('reports a Windows menu without blur as a rounded face over the tab', () => {
    const frames: FrameRequestCallback[] = [];
    vi.stubGlobal('requestAnimationFrame', (cb: FrameRequestCallback) => frames.push(cb));
    const flush = () => frames.splice(0).forEach((cb) => cb(0));
    const menu = document.createElement('div');
    menu.className = 'ov mn';
    menu.style.borderRadius = '9px';
    menu.getBoundingClientRect = () => new DOMRect(20, 30, 120, 80);
    document.body.append(menu);
    platform.os = 'windows';
    try {
      setHole(window, 't-menu', { x: 0, y: 40, width: 300, height: 200, radius: 8 });
      flush();
      const args = invoke.mock.calls.filter(([command]) => command === 'browser_layer_set').at(-1)?.[1];
      expect(args).toMatchObject({
        hits: [],
        glass: [{ x: 20, y: 40, width: 120, height: 70, radius: 9, corners: 4 | 8 }],
      });
    } finally {
      void clearHole('t-menu');
      menu.remove();
      flush();
      flush();
      platform.os = 'macos';
      vi.unstubAllGlobals();
    }
  });
});

describe('clearHole', () => {
  // 잡는 결함: 구멍을 닫은 장이 나오기 전에 끝났다고 알려 웹뷰가 먼저 숨고, 뚫린 구멍으로 창 바탕이 한 장 비친다. 창이 가려지면 장이
  // 나오지 않으므로 그때도 기다리면 웹뷰가 숨지 않은 채 남는다.
  it('ends once the frame without the hole is out, or right away when the window draws no frames', async () => {
    const frames: FrameRequestCallback[] = [];
    vi.stubGlobal('requestAnimationFrame', (cb: FrameRequestCallback) => frames.push(cb));
    const flush = () => frames.splice(0).forEach((cb) => cb(0));
    const path = () => document.documentElement.style.getPropertyValue('--layer-win');
    const ended = vi.fn();
    const settle = () => new Promise((r) => setTimeout(r, 0));

    setHole(window, 't2', { x: 10, y: 40, width: 300, height: 200, radius: 8 });
    flush();
    void clearHole('t2').then(ended);
    flush(); // 닫은 모습을 그리는 장
    await settle();
    expect(path()).toBe('');
    expect(ended).not.toHaveBeenCalled();
    flush();
    await settle();
    expect(ended).toHaveBeenCalledTimes(1);

    setHole(window, 't2', { x: 10, y: 40, width: 300, height: 200, radius: 8 });
    flush();
    void clearHole('t2').then(ended);
    vi.spyOn(document, 'hidden', 'get').mockReturnValue(true);
    document.dispatchEvent(new Event('visibilitychange'));
    await settle();
    expect(ended).toHaveBeenCalledTimes(2);
    vi.restoreAllMocks();
    vi.unstubAllGlobals();
  });
});

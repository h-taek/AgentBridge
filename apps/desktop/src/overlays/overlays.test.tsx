// 오버레이 띄우기(계획 3.6절). jsdom에 OverlayHost를 달고 키·클릭으로 고른다.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { render } from 'solid-js/web';
import { OverlayHost } from './host';
import { confirm, dockToasts, onStayingToast, openMenu, openPopover, overlayCovers, overlayOpen, toast } from '.';

let dispose: () => void;
beforeEach(() => {
  dispose = render(() => <OverlayHost />, document.body);
});
afterEach(() => dispose());

const key = (k: string) => window.dispatchEvent(new KeyboardEvent('keydown', { key: k, bubbles: true }));
const item = (label: string) =>
  [...document.querySelectorAll<HTMLElement>('.mn .it')].find((el) => el.textContent?.includes(label))!;

describe('confirm', () => {
  // 잡는 결함: Esc가 확인 창을 닫지 않거나 '닫기'(주 단추)로 처리돼 세션이 끝난다. Enter가 주 단추로 가지 않는다.
  it('resolves null on Escape and the primary action on Enter', async () => {
    const actions = [
      { id: 'cancel', label: '취소' },
      { id: 'close', label: '닫기', primary: true },
    ];
    const first = confirm({ title: 'a', actions });
    key('Escape');
    expect(await first).toBeNull();
    expect(overlayOpen()).toBe(false);

    const second = confirm({ title: 'b', actions });
    document.body.focus();
    key('Enter');
    expect(await second).toBe('close');
  });
});

describe('menu', () => {
  // 잡는 결함: 꺼진 항목이 실행되거나, 새 메뉴가 앞 메뉴를 닫지 않아 앞 Promise가 끝나지 않는다(누른 동작이 영영 안 끝남).
  it('ignores disabled items and settles the previous menu with null', async () => {
    const first = openMenu(new DOMRect(10, 10, 0, 0), [{ id: 'x', label: 'X' }]);
    const second = openMenu(new DOMRect(10, 10, 0, 0), [
      { id: 'off', label: 'Off', disabled: true },
      { separator: true },
      { id: 'on', label: 'On' },
    ]);
    expect(await first).toBeNull();

    item('Off').click();
    expect(overlayOpen()).toBe(true);
    key('ArrowDown');
    key('Enter');
    expect(await second).toBe('on');
  });

  // 잡는 결함: 하위 메뉴 항목을 골라도 바깥 메뉴의 Promise가 그 id로 끝나지 않는다.
  it('resolves with a child item id', async () => {
    const picked = openMenu(new DOMRect(10, 10, 0, 0), [{ id: 'more', label: 'More', children: [{ id: 'deep', label: 'Deep' }] }]);
    item('More').dispatchEvent(new MouseEvent('mouseenter'));
    await Promise.resolve();
    item('Deep').click();
    expect(await picked).toBe('deep');
  });
});

describe('confirm placement', () => {
  // 잡는 결함: 확인 창이 떠 있는 동안 창 높이가 줄면 처음 잰 자리에 남아 창 밖으로 밀려난다.
  it('places itself again when the window is resized', async () => {
    const height = (h: number) => Object.defineProperty(window, 'innerHeight', { value: h, configurable: true });
    height(900);
    const pending = confirm({ title: 't', actions: [{ id: 'ok', label: 'OK', primary: true }] });
    await Promise.resolve();
    const box = document.querySelector<HTMLElement>('.dlg')!;
    const before = box.style.top;
    height(400);
    window.dispatchEvent(new Event('resize'));
    expect(box.style.top).not.toBe(before);
    expect(parseFloat(box.style.top)).toBeLessThanOrEqual(400 * 0.32);
    key('Escape');
    await pending;
  });
});

describe('focus', () => {
  // 잡는 결함: 메뉴·확인 창이 떠도 초점이 뒤 화면(터미널 입력 칸)에 남아 방향키·Enter·Esc가 그리로 새고, 닫힌 뒤 초점이 돌아오지 않는다.
  // 확인 창에서 Tab이 창 밖(뒤 화면)으로 나간다.
  it('moves focus into the top overlay, traps Tab in the dialog and gives it back', async () => {
    const term = document.createElement('textarea');
    document.body.appendChild(term);
    const leaked = vi.fn();
    term.addEventListener('keydown', leaked);
    term.focus();
    const press = (k: string, shiftKey = false) =>
      document.activeElement!.dispatchEvent(new KeyboardEvent('keydown', { key: k, shiftKey, bubbles: true, cancelable: true }));

    const menu = openMenu(new DOMRect(10, 10, 0, 0), [{ id: 'a', label: 'A' }]);
    await Promise.resolve();
    expect(document.activeElement?.closest('.mn')).not.toBeNull();
    press('ArrowDown');
    press('Enter');
    expect(await menu).toBe('a');
    expect(document.activeElement).toBe(term);

    const dialog = confirm({
      title: 't',
      actions: [
        { id: 'cancel', label: 'Cancel' },
        { id: 'ok', label: 'OK', primary: true },
      ],
    });
    await Promise.resolve();
    const buttons = [...document.querySelectorAll<HTMLButtonElement>('.dlg button')];
    expect(document.activeElement).toBe(buttons[1]);
    press('Tab');
    expect(document.activeElement).toBe(buttons[0]);
    press('Tab', true);
    expect(document.activeElement).toBe(buttons[1]);
    press('Escape');
    expect(await dialog).toBeNull();
    expect(document.activeElement).toBe(term);
    expect(leaked).not.toHaveBeenCalled();
    term.remove();
  });
});

describe('menu highlight', () => {
  // 잡는 결함: 현재 고른 항목을 미리 짚어 열라고 해도 짚이지 않아, 열자마자 Enter를 눌러도 아무것도 고르지 않는다(메모 세션 고르기).
  it('opens with the highlighted item ready for Enter', async () => {
    const picked = openMenu(new DOMRect(10, 10, 0, 0), [{ id: 'a', label: 'A' }, { id: 'b', label: 'B' }], { highlight: 'b' });
    await Promise.resolve();
    expect(document.querySelector('.mn .it.hi')?.textContent).toContain('B');
    key('Enter');
    expect(await picked).toBe('b');
  });
});

describe('overlayCovers', () => {
  const web = { x: 100, y: 100, width: 400, height: 300 };
  const box = (left: number, top: number, width: number, height: number) => () =>
    ({ left, top, width, height, right: left + width, bottom: top + height, x: left, y: top, toJSON: () => ({}) }) as DOMRect;

  // 잡는 결함: 알림이 웹 페이지와 겹치는데 가림으로 치지 않아 웹뷰 밑에 깔려 안 보인다. 반대로 웹 페이지와 상관없는 자리의 툴팁까지 가림으로 쳐서
  // 웹 페이지가 사진으로 바뀌고 입력 초점을 잃는다. 확인 창은 창 전체를 가린다.
  it('covers a web page only where an overlay really overlaps it, and everywhere under a dialog', async () => {
    expect(overlayCovers(web)).toBe(false);

    const tip = openPopover(new DOMRect(5, 700, 100, 20), () => <span>tip</span>);
    const pop = document.querySelector<HTMLElement>('.ov')!;
    pop.getBoundingClientRect = box(5, 700, 120, 30);
    expect(overlayCovers(web)).toBe(false);
    pop.getBoundingClientRect = box(300, 300, 100, 30);
    expect(overlayCovers(web)).toBe(true);
    tip();
    expect(overlayCovers(web)).toBe(false);

    const note = toast({ kind: 'warn', message: '알림' });
    const el = document.querySelector<HTMLElement>('.tst')!;
    el.getBoundingClientRect = box(1100, 700, 340, 60);
    expect(overlayCovers(web)).toBe(false);
    el.getBoundingClientRect = box(400, 300, 340, 60);
    expect(overlayCovers(web)).toBe(true);
    el.querySelector<HTMLElement>('.x')!.click();
    await note;
    expect(overlayCovers(web)).toBe(false);

    const dialog = confirm({ title: 't', actions: [{ id: 'ok', label: 'OK', primary: true }] });
    expect(overlayCovers({ x: 5000, y: 5000, width: 1, height: 1 })).toBe(true);
    key('Escape');
    await dialog;
    expect(overlayCovers(web)).toBe(false);
  });
});

describe('알림 자리', () => {
  // 잡는 결함: 왼쪽 패널이 알림 자리를 냈는데 알림이 여전히 창 구석(브라우저 탭 웹뷰 위)에 그려져 웹 페이지를 사진으로 바꾼다. 패널이 접혀
  // 자리가 사라질 때 떠 있던 알림이 같이 사라진다.
  // 기대값 출처: spec/02 6.1절(알림은 왼쪽 패널 바닥 줄 위, 패널이 접혀 있으면 창 오른쪽 아래).
  it('쌓을 자리가 있으면 그 안에, 자리를 거두면 창 구석으로 옮겨 남긴다', async () => {
    const panel = document.createElement('div');
    document.body.appendChild(panel);
    const closePanel = render(() => <div ref={dockToasts} />, panel);
    const note = toast({ kind: 'warn', message: '경고' });
    expect(panel.querySelector('.tst')?.textContent).toContain('경고');

    closePanel();
    expect(panel.querySelector('.tst')).toBeNull();
    const el = document.querySelector<HTMLElement>('.tst')!;
    expect(el.textContent).toContain('경고');
    el.querySelector<HTMLElement>('.x')!.click();
    await note;
    panel.remove();
  });

  // 잡는 결함: 6초 뒤 사라지는 안내 알림에도 접힌 패널을 펼쳐 가운데 칸 폭이 오락가락하거나, 닫을 때까지 남는 경고·단추 달린 알림에 펼치지 않아
  // 알림이 창 구석에서 웹 페이지를 계속 멈춘다.
  // 기대값 출처: spec/02 6.1절.
  it('닫을 때까지 남는 알림이 뜰 때만 알린다', () => {
    const seen: string[] = [];
    const off = onStayingToast(() => seen.push('x'));
    void toast({ kind: 'info', message: '안내' });
    expect(seen).toEqual([]);
    void toast({ kind: 'warn', message: '경고' });
    void toast({ kind: 'info', message: '고를 것', actions: [{ id: 'a', label: 'A' }] });
    expect(seen).toEqual(['x', 'x']);
    off();
  });
});

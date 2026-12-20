import { afterEach, expect, it, vi } from 'vitest';
import { render } from 'solid-js/web';
import { overlayState } from '../../overlays';
import { MoreMenu } from './MoreMenu';
import { setViewport } from './viewport';

vi.mock('./api', () => ({ setEmulation: vi.fn() }));

afterEach(() => overlayState.menu()?.resolve(null));

it('checks the current preset or appends the current custom size', async () => {
  const dispose = render(() => <MoreMenu tabId="menu-test" />, document.body);
  const button = document.querySelector<HTMLButtonElement>('.vp-more')!;
  await setViewport('menu-test', { kind: 'size', width: 375, height: 812, mobile: true });
  button.click();
  expect(overlayState.menu()!.items.filter((i) => 'checked' in i && i.checked).map((i) => 'id' in i && i.id)).toEqual(['mobile']);
  overlayState.menu()!.resolve(null);
  await setViewport('menu-test', { kind: 'size', width: 901, height: 701, mobile: false });
  button.click();
  expect(overlayState.menu()!.items.at(-1)).toMatchObject({ label: '901 × 701', checked: true });
  dispose();
});

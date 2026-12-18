// @vitest-environment jsdom
import { render } from 'solid-js/web';
import { describe, expect, it } from 'vitest';
import { Icon } from './icons';

describe('Icon', () => {
  // 잡는 결함: 아이콘 모양을 한 번만 만들어 돌려 쓰면 같은 아이콘이 마지막에 그린 한 자리에만 남고 앞 자리는 빈 svg가 된다.
  it('draws the same icon in every place it is used', () => {
    const root = document.createElement('div');
    const dispose = render(
      () => (
        <>
          <Icon name="x" />
          <Icon name="x" />
          <Icon name="file" />
          <Icon name="file" />
        </>
      ),
      root,
    );
    const svgs = [...root.querySelectorAll('svg')];
    expect(svgs).toHaveLength(4);
    expect(svgs.every((s) => s.childElementCount > 0)).toBe(true);
    dispose();
  });
});

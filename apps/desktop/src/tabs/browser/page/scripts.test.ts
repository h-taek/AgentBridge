import { expect, it } from 'vitest';
import { pageScript, worldScript } from '../pickerScript';

// 잡는 결함: 함수 직렬화 또는 번들 연결로 웹뷰에 넣는 글의 구문이 깨진다.
it('parses both injected scripts', async () => {
  expect(() => new Function(pageScript())).not.toThrow();
  const world = await worldScript();
  expect(() => new Function(world)).not.toThrow();
});

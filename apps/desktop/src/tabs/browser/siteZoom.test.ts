// 사이트별 배율(spec/02 6.3절). 기대값은 spec 문장과 뷰어 배율 단계(spec/02 5.3절: …, 100, 110, 125, …)다.
import { beforeEach, describe, expect, it, vi } from 'vitest';

const written: unknown[] = [];
vi.mock('../../app_store/api', () => ({
  readStore: async () => ({ sites: { 'example.com': 125 } }),
  writeStore: async (_name: string, data: unknown) => void written.push(structuredClone(data)),
}));

beforeEach(() => {
  written.length = 0;
  vi.resetModules();
});

describe('site zoom', () => {
  // 잡는 결함: 한 사이트의 배율이 다른 사이트(포트가 다른 곳 포함)로 번지거나, 단계가 뷰어 단계와 어긋나거나, 100%로 되돌려도
  // 저장 파일에 남거나, 앱을 다시 열었을 때 저장된 배율을 읽지 않는다.
  it('keeps a zoom per host and forgets a site reset to 100%', async () => {
    const z = await import('./siteZoom');
    await z.loadSiteZoom();
    expect(z.zoomOf('example.com')).toBe(125);

    await z.stepSiteZoom('github.com', 1);
    expect(z.zoomOf('github.com')).toBe(110);
    expect(z.zoomOf('localhost:3000')).toBe(100);

    await z.stepSiteZoom('example.com', 0);
    expect(z.zoomOf('example.com')).toBe(100);
    expect(written.at(-1)).toEqual({ sites: { 'github.com': 110 } });
  });

  // 잡는 결함: 웹 주소가 아닌 것(파일·빈 문서)도 사이트로 잡아 배율을 기억하거나, 포트를 빼 다른 개발 서버끼리 배율이 섞인다.
  it('takes the host with port of web addresses only', async () => {
    const { siteOf } = await import('./siteZoom');
    expect(siteOf('http://localhost:5173/a?b')).toBe('localhost:5173');
    expect(siteOf('file:///tmp/a.html')).toBeNull();
    expect(siteOf('about:blank')).toBeNull();
  });
});

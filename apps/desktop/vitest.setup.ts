// jsdom에 없는 것 가운데 편집기(Monaco)가 만들 때 부르는 것.
if (typeof window !== 'undefined') {
  const nothing = class {
    observe() {}
    unobserve() {}
    disconnect() {}
  };
  globalThis.ResizeObserver ??= nothing as unknown as typeof ResizeObserver;
  globalThis.IntersectionObserver ??= nothing as unknown as typeof IntersectionObserver;
  window.matchMedia ??= ((media: string) => ({ media, matches: false, addEventListener() {}, removeEventListener() {} })) as unknown as typeof matchMedia;
}

// 번들하지 못해 out/vendor로 복사해 싣는 웹뷰 에셋(xterm). [패키지, 복사할 하위 항목]이다.
// esbuild.mjs가 복사하고 scripts/build-notice.mjs가 이 패키지들의 라이선스 고지를 NOTICE에 넣는다.
export const XTERM_VENDOR = [
  ['@xterm/xterm', ['css', 'lib', 'package.json']],
  ['@xterm/addon-fit', ['lib', 'package.json']],
  ['@xterm/addon-webgl', ['lib', 'package.json']],
  ['@xterm/addon-unicode11', ['lib', 'package.json']],
];

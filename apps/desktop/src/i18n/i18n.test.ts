import { describe, expect, it, vi } from 'vitest';
import { buildDictionaries, pickLanguage, translate } from './index';

describe('pickLanguage', () => {
  // 잡는 결함: 설정이 없을 때 한국어 외 시스템에서 한국어가 뜨거나, 설정한 언어가 시스템 언어에 밀린다.
  it('uses the setting first, then Korean only when the system language is Korean', () => {
    expect(pickLanguage('en', 'ko-KR')).toBe('en');
    expect(pickLanguage('ko', 'en-US')).toBe('ko');
    expect(pickLanguage(undefined, 'ko-KR')).toBe('ko');
    expect(pickLanguage(undefined, 'ko')).toBe('ko');
    for (const system of ['en-US', 'ja-JP', 'zh-Hans-CN', '', undefined, null]) {
      expect(pickLanguage(undefined, system)).toBe('en');
    }
    // 한국어가 아닌 언어 중 'ko'로 시작하는 태그(Konkani 등)
    for (const system of ['kok', 'kok-IN', 'kos', 'kon-CD']) expect(pickLanguage(undefined, system)).toBe('en');
    for (const system of ['ko_KR', 'KO-kr', 'ko-Hang-KR']) expect(pickLanguage(undefined, system)).toBe('ko');
    // 앱 설정 파일이 손으로 고쳐져 모르는 값이 들어온 경우
    expect(pickLanguage('fr', 'ko-KR')).toBe('ko');
    expect(pickLanguage('fr', 'en-US')).toBe('en');
  });
});

describe('dictionaries', () => {
  const dicts = buildDictionaries({
    './shell.ko.json': { 'left.new': '새 세션', 'done': '요약 완료 ({0}ms)' },
    './shell.en.json': { 'left.new': 'New session', 'done': 'Summary done ({0}ms)', 'only-en': 'English only' },
    './home.ko.json': { 'left.new': '홈의 같은 키' },
    './notes.txt': { x: 'ignored' },
  });

  // 잡는 결함: 이름공간이 다른 두 파일의 같은 키가 서로를 덮어쓴다.
  it('keeps the same key in different namespaces apart', () => {
    expect(translate(dicts, 'ko', 'shell.left.new')).toBe('새 세션');
    expect(translate(dicts, 'ko', 'home.left.new')).toBe('홈의 같은 키');
  });

  // 잡는 결함: 한쪽 언어에만 있는 키가 빈 문자열이나 undefined로 화면에 나온다. {0} 자리가 채워지지 않는다.
  it('fills variables and falls back to the other language, then to the key', () => {
    expect(translate(dicts, 'ko', 'shell.done', [120])).toBe('요약 완료 (120ms)');
    expect(translate(dicts, 'en', 'shell.done', { 0: 7 })).toBe('Summary done (7ms)');
    expect(translate(dicts, 'ko', 'shell.only-en')).toBe('English only');
    expect(translate(dicts, 'ko', 'shell.missing')).toBe('shell.missing');
  });
});

describe('initial language', () => {
  // 잡는 결함: 처음 언어를 시스템 언어로 정하고도 문서의 lang이 index.html의 'ko' 그대로라 영어 시스템에서 lang이 틀린다.
  it('sets the document lang from the system language when the module loads', async () => {
    for (const [system, expected] of [['ko-KR', 'ko'], ['en-US', 'en'], ['kok-IN', 'en']] as const) {
      vi.spyOn(globalThis.navigator, 'languages', 'get').mockReturnValue([system]);
      document.documentElement.lang = 'unset';
      vi.resetModules();

      const i18n = await import('./index');

      expect(i18n.language()).toBe(expected);
      expect(document.documentElement.lang).toBe(expected);
      vi.restoreAllMocks();
    }
  });
});

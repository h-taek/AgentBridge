// 문구(계획 3.8절). 이름공간마다 `<이름공간>.ko.json`·`<이름공간>.en.json` 한 쌍이고, 파일 안 키는 이름공간을 뺀 나머지다.
// 파일 `shell.ko.json`의 `"left.newSession"`은 `t('shell.left.newSession')`로 읽는다. 이름공간은 모듈 폴더 이름이고
// 그 모듈을 맡은 배치가 그 파일을 맡는다. 새 이름공간은 파일만 더하면 glob이 모은다.
import { createSignal } from 'solid-js';
import { errorMessage, type Text } from '@ergane/ui/messages';
import { hostOs, type Os } from '@ergane/ui/platform';

export type Language = 'ko' | 'en';
export type Dictionary = Record<string, string>;
export type Dictionaries = Record<Language, Dictionary>;
export type Vars = readonly (string | number)[] | Record<string, string | number>;

const OTHER: Record<Language, Language> = { ko: 'en', en: 'ko' };

/** 앱 설정의 언어가 있으면 그것, 없으면 시스템 언어. 언어 태그의 주 언어가 정확히 `ko`일 때만 한국어이고 그 밖은 영어다(`kok` 등은 한국어가 아니다). */
export function pickLanguage(setting: unknown, system: string | undefined | null): Language {
  if (setting === 'ko' || setting === 'en') return setting;
  return system?.split(/[-_]/, 1)[0].toLowerCase() === 'ko' ? 'ko' : 'en';
}

/** `import.meta.glob` 결과(경로 → 파일 내용)를 언어별 사전으로 모은다. 키 앞에 이름공간을 붙인다. */
export function buildDictionaries(files: Record<string, Dictionary>): Dictionaries {
  const out: Dictionaries = { ko: {}, en: {} };
  for (const [path, entries] of Object.entries(files)) {
    const m = /([^/]+)\.(ko|en)\.json$/.exec(path);
    if (!m) continue;
    for (const [key, text] of Object.entries(entries)) out[m[2] as Language][`${m[1]}.${key}`] = text;
  }
  return out;
}

/** `{0}`·`{name}` 자리를 vars로 채운다. 현재 언어에 없는 키는 다른 언어, 그것도 없으면 키 그대로다. */
export function translate(dicts: Dictionaries, language: Language, key: string, vars?: Vars, os: Os = hostOs): string {
  const windows = `${key}.windows`;
  if (os === 'windows' && (Object.hasOwn(dicts[language], windows) || Object.hasOwn(dicts[OTHER[language]], windows))) key = windows;
  const text = dicts[language][key] ?? dicts[OTHER[language]][key] ?? key;
  if (!vars) return text;
  const values = vars as Record<string, string | number>;
  return text.replace(/\{(\w+)\}(\.?)/g, (whole, name: string, dot: string) => {
    if (!(name in values)) return whole;
    const value = String(values[name]);
    // 오류 문장은 마침표로 끝난다. 문장 가운데에 들어가면 마침표가 겹친다.
    return dot && value.endsWith('.') ? value : value + dot;
  });
}

const dictionaries = buildDictionaries(
  import.meta.glob<Dictionary>('./*.{ko,en}.json', { eager: true, import: 'default' }),
);

function systemLanguage(): string | undefined {
  return globalThis.navigator?.languages?.[0] ?? globalThis.navigator?.language;
}

const [language, setCurrent] = createSignal<Language>(pickLanguage(undefined, systemLanguage()));
export { language };

/** 앱 설정의 언어를 반영한다. `undefined`면 시스템 언어를 따른다. */
export function setLanguage(setting?: Language): void {
  const next = pickLanguage(setting, systemLanguage());
  setCurrent(next);
  document.documentElement.lang = next;
}

// 설정을 읽기 전에도 문서의 lang이 처음 정한 언어와 맞게 한다(index.html의 기본값은 설정과 무관하다).
setLanguage();

export function t(key: string, vars?: Vars, os: Os = hostOs): string {
  return translate(dictionaries, language(), key, vars, os);
}

/** core나 백엔드가 준 오류를 표시 언어의 문장으로 만든다. 문구가 없는 오류는 공통 문장으로 보이므로 원문을 로그에 남긴다. */
export function errorSentence(kind: string, raw: string, text: Text | null | undefined): string {
  if (!text) console.warn(`[오류] ${kind}: ${raw}`);
  return errorMessage(language(), kind, text, hostOs);
}

/** 영어 문구. 한국어 화면에서도 명령을 영어 이름(VS Code에서 익은 이름)으로 찾게 할 때 쓴다. */
export function tEnglish(key: string, vars?: Vars): string {
  return translate(dictionaries, 'en', key, vars);
}

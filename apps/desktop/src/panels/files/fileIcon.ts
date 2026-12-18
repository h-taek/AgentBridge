// 파일 트리 줄의 파일·폴더 종류별 아이콘. Symbols 아이콘 테마 0.0.26(MIT, Miguel Solorio, github.com/miguelsolorio/vscode-symbols)의
// 대응표(symbol-icon-theme.json)와 SVG를 고치지 않고 apps/desktop/vendor/symbols에 옮겨 두었다. 고지는 scripts/build-notice.mjs가 싣는다.
//
// 고르는 순서는 VS Code 아이콘 테마와 같다. 대응표 키와 이름은 소문자로 맞춘다.
// - 파일: 파일 이름(fileNames) → 확장자(fileExtensions, 'a.d.ts'면 'd.ts' 다음 'ts' — 긴 것부터) → 기본 파일 아이콘
// - 폴더: 폴더 이름(folderNames) → 기본 폴더 아이콘. 이 테마는 펼친 폴더 아이콘을 따로 두지 않는다.
// 정의(iconDefinitions)가 없는 id를 가리키는 항목은 VS Code처럼 건너뛴다(0.0.26의 확장자 less가 그렇다).
// 언어 id로 고르는 칸(languageIds)은 VS Code의 확장자 → 언어 표가 있어야 해서 쓰지 않는다.

interface Theme {
  iconDefinitions: Record<string, { iconPath: string }>;
  file: string;
  folder: string;
  fileNames: Record<string, string>;
  fileExtensions: Record<string, string>;
  folderNames: Record<string, string>;
}

const VENDOR = '../../../vendor/symbols/';
const theme = Object.values(import.meta.glob('../../../vendor/symbols/symbol-icon-theme.json', { eager: true, import: 'default' }))[0] as Theme;
const urls = import.meta.glob('../../../vendor/symbols/icons/**/*.svg', { eager: true, query: '?url', import: 'default' }) as Record<string, string>;

const lower = (table: Record<string, string>) =>
  new Map(Object.entries(table).filter(([, v]) => v in theme.iconDefinitions).map(([k, v]) => [k.toLowerCase(), v]));
const fileNames = lower(theme.fileNames);
const fileExtensions = lower(theme.fileExtensions);
const folderNames = lower(theme.folderNames);

const urlOf = (id: string) => urls[VENDOR + theme.iconDefinitions[id].iconPath.replace(/^\.\//, '')];

/** 대응표에서 고른 아이콘 id. */
export function fileIconId(name: string, isDir: boolean): string {
  const n = name.toLowerCase();
  if (isDir) return folderNames.get(n) ?? theme.folder;
  const byName = fileNames.get(n);
  if (byName) return byName;
  for (let i = n.indexOf('.'); i >= 0; i = n.indexOf('.', i + 1)) {
    const byExt = fileExtensions.get(n.slice(i + 1));
    if (byExt) return byExt;
  }
  return theme.file;
}

/** 그 아이콘 SVG의 주소. */
export function fileIconUrl(name: string, isDir: boolean): string {
  return urlOf(fileIconId(name, isDir));
}

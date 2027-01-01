import { nameOf } from '../../../core/ref';
// 줄바꿈하는 파일을 가린다. Monaco 묶음을 불러오기 전에도 쓰므로 따로 둔다.
// 구조화 파일은 줄바꿈하면 열·중괄호 짝이 줄마다 흩어지므로 가로로 스크롤한다(CSV·TSV·JSON·JSONL·NDJSON·XML·plist).
const STRUCTURED = /\.(csv|tsv|jsonc?|jsonl|ndjson|xml|plist|code-workspace)$|^\.(prettierrc|eslintrc|babelrc|swcrc)$/;

/** 이 파일의 긴 줄을 편집기 폭에 맞춰 줄바꿈하는가. 구조화 파일만 아니면 줄바꿈한다. */
export function wrapsLines(path: string): boolean {
  return !STRUCTURED.test(nameOf(path));
}

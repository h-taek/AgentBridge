// 파일 줄 표시에 쓰는 작은 도우미.

export function splitPath(path: string): { name: string; dir: string } {
  const i = path.lastIndexOf('/');
  return i < 0 ? { name: path, dir: '' } : { name: path.slice(i + 1), dir: path.slice(0, i) };
}

const LETTER_CLASS: Record<string, string> = { M: 'm', A: 'a', D: 'd', R: 'r', C: 'c', T: 't', U: 'u', '!': 'x' };

/** 상태 글자의 색 클래스(git.css `.s.m` …). */
export const statusClass = (status: string) => LETTER_CLASS[status] ?? 'm';

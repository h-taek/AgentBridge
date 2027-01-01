// 머리 줄 경로 글자: 레포 폴더(기본 뿌리) 아래는 레포 기준 상대 경로(목업 10), 더한 뿌리 아래는 '뿌리 폴더 이름/상대 경로'
// (검색과 같음, spec/02 6.4절), 그 밖(core 설정 파일)은 홈을 ~로 줄인 절대 경로.
import { path as paths } from '@ergane/ui/platform';

const under = (path: string, root: string) => paths.isUnder(root, path) ? paths.relative(root, path) : null;

/** `roots`의 첫째는 레포 폴더다. */
export function displayPath(path: string, roots: readonly string[], home: string | null): string {
  const [repo, ...extra] = roots;
  const show = (text: string) => paths.show(text, paths.isWindows(path) ? 'windows' : 'macos');
  const inRepo = repo ? under(path, repo) : null;
  if (inRepo !== null) return show(inRepo);
  for (const root of extra) {
    const rel = under(path, root);
    if (rel !== null) return show(paths.join(paths.name(root) || root, rel));
  }
  if (home) {
    const rel = under(path, home);
    if (rel !== null) return show(`~/${rel}`);
  }
  return show(path);
}

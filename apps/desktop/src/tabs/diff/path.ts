// 메모 블록의 파일 경로(spec/02 6.6절: 워크스페이스 기준). git 응답의 경로는 저장소 맨 위(`root`) 기준이다.
// 워크스페이스가 저장소 안에 있으면 워크스페이스 폴더에서 본 상대 경로로 바꾸고, 밖이면 저장소 기준 그대로 둔다.

import { path as paths } from '@ergane/ui/platform';
import { containsPath, joinRef, pathOf, relativeTo, samePath } from '../../core/ref';

export function blockFilePath(root: string, workspace: string | null, repoPath: string): string {
  if (!workspace || !containsPath(root, workspace) || samePath(root, workspace)) return repoPath;
  const wsSegs = relativeTo(root, workspace).split('/').filter(Boolean);
  const fileSegs = repoPath.split('/').filter(Boolean);
  // 공통 폴더 앞부분만 센다(파일 이름은 빼고).
  let k = 0;
  const windows = paths.isWindows(pathOf(root));
  while (k < wsSegs.length && k < fileSegs.length - 1) {
    const same = windows ? samePath(joinRef(root, wsSegs[k]), joinRef(root, fileSegs[k])) : wsSegs[k] === fileSegs[k];
    if (!same) break;
    k++;
  }
  const ups = wsSegs.length - k;
  return [...Array<string>(ups).fill('..'), ...fileSegs.slice(k)].join('/');
}

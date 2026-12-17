// `git_file_versions` 감싸기(계획 D6.1). 저장소 뿌리 기준 `path`를 받아 옛·새 글과 이진·큰 파일 표시를 돌려준다.
import { call } from '../../invoke';
import type { DiffSource } from '../../state/model';

export interface GitFileVersions {
  /** 옛 쪽 글. 그 쪽에 파일이 없으면 null. */
  old: string | null;
  /** 새 쪽 글. 그 쪽에 파일이 없으면 null. */
  new: string | null;
  binary?: boolean;
  /** 10MiB를 넘어 글을 싣지 않았다. */
  tooLarge?: boolean;
}

/** pr 출처는 D7이 다룬다. 여기서는 부르지 않는다. */
export function gitFileVersions(src: Exclude<DiffSource, { source: 'pr' }>): Promise<GitFileVersions> {
  const args: Record<string, unknown> = { cwd: src.cwd, path: src.path, source: src.source };
  if (src.source === 'commit') args.sha = src.sha;
  return call<GitFileVersions>('git_file_versions', args);
}

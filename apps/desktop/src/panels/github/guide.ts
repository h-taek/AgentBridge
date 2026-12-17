// 읽기·쓰기 오류를 화면의 안내로 바꾼다(spec/02 6.7절 •4, 계획 8.1절 5번). 앱은 계속 돈다.
// - `gh` 없음(`tool-missing`) → 설치 안내, 로그인 없음 → `gh auth login` 안내, GitHub 원격 없음 → '이 레포는 GitHub 원격이 없다'.
// - 그 밖의 오류는 `gh`가 낸 글을 그대로 보인다.
import { toAppError } from '../../invoke';
import { t } from '../../i18n';

export type GuideKind = 'no-gh' | 'login' | 'no-remote' | 'repo-changed' | 'error';

export interface Guide {
  kind: GuideKind;
  message: string;
}

export function guideOf(e: unknown): Guide {
  const err = toAppError(e);
  if (err.kind === 'tool-missing') return { kind: 'no-gh', message: t('github.guide.noGh') };
  const reason = (err.data as { reason?: string } | undefined)?.reason;
  if (err.kind === 'invalid' && reason === 'not-logged-in') return { kind: 'login', message: t('github.guide.login') };
  if (err.kind === 'invalid' && reason === 'no-github-remote') return { kind: 'no-remote', message: t('github.guide.noRemote') };
  if (err.kind === 'invalid' && reason === 'repo-changed') {
    const d = err.data as { expected?: string; actual?: string };
    return { kind: 'repo-changed', message: t('github.guide.repoChanged', [d.expected ?? '', d.actual ?? '']) };
  }
  return { kind: 'error', message: err.message };
}

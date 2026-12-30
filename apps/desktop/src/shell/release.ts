// 지우려는·지운 프로젝트를 이 화면에서 내려놓는다(spec/02 6.1절). 다른 화면이 프로젝트를 지울 때 core가 `workspace.release`를
// 보내고, 끊겨 있다가 지난 목록을 다시 보낸 때에는 그 답이 지운 프로젝트를 알려 준다. 어느 쪽이든 묻지 않고 저장한 뒤 탭을
// 닫고 목록에서 뺀다. 저장하지 못한 수정이 있으면 그대로 둔다.
import type { ReleasePhase } from '@ergane/ui/protocol';
import { on, request } from '../core/client';
import { deviceOf, LOCAL } from '../core/ref';
import { t } from '../i18n';
import { toast } from '../overlays';
import { listedEntry } from '../state/actions';
import { forgetWorkspace, setDeletedHandler, state } from '../state/store';
import { projectTabs, saveWithoutAsking } from './actions';

/** 저장하지 못한 것의 이름을 돌려준다. 비었고 `phase`가 'close'면 목록에서 뺐다. */
async function releaseProject(path: string, phase: ReleasePhase): Promise<string[]> {
  const unsaved = await saveWithoutAsking(projectTabs(path));
  if (unsaved.length === 0 && phase === 'close') forgetWorkspace(path);
  return unsaved;
}

/** 공통 틀이 한 번 부른다. */
export function connectRelease(): () => void {
  setDeletedHandler((paths) => {
    for (const path of paths) {
      void releaseProject(path, 'close').then((unsaved) => {
        if (unsaved.length > 0) void toast({ kind: 'warn', message: t('shell.left.deletedKept', [unsaved.join(', ')]) });
      });
    }
  });
  return on('workspace.release', (p, _epoch, device = LOCAL) => {
    const path = state.listed.find((x) => deviceOf(x) === device && listedEntry(state, x)?.workspaceId === p.workspaceId);
    void (path ? releaseProject(path, p.phase) : Promise.resolve([])).then((unsaved) =>
      // 답을 보내지 못하면(끊김) core는 이 화면을 떠난 것으로 본다.
      request('workspace.released', { requestId: p.requestId, unsaved }, device).catch(() => undefined),
    );
  });
}

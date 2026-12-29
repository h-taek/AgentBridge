// 파일 패널 아래 막대(목업 01 .rfoot): 왼쪽 '작업 공간 편집'(메뉴: 폴더 추가 · 구성 파일 열기, 목업 11), 오른쪽 새 파일 · 새 폴더.
// 미리 보기(새 세션 화면이 고른, 열린 워크스페이스가 아닌 폴더)에서는 셋 다 끈다.
import { t } from '../../i18n';
import { openMenu } from '../../overlays';
import { Icon } from '../../ui/icons';
import { treeFor } from './controller';

export function FilesFoot(props: { workspacePath: string; cwd: string }) {
  const tree = () => treeFor(props.workspacePath);
  const edit = async (e: MouseEvent & { currentTarget: HTMLElement }) => {
    const items = [
      { id: 'add', label: t('files.addRoots') },
      { id: 'open', label: t('files.openLayout') },
    ];
    const picked = await openMenu(e.currentTarget.getBoundingClientRect(), items, { probe: 'overlay.wsedit' });
    if (picked === 'add') await tree().addRootsFromDialog();
    if (picked === 'open') await tree().openLayout();
  };
  return (
    <>
      <button
        type="button"
        class="ib ff"
        disabled={tree().preview()}
        title={t('files.editWorkspace')}
        data-probe="files.foot.edit"
        onClick={(e) => void edit(e)}
      >
        <Icon name="ws-edit" />
      </button>
      <span class="sp" />
      <button
        type="button"
        class="ib ff"
        disabled={tree().preview()}
        title={t('files.newFile')}
        data-probe="files.foot.newFile"
        onClick={() => void tree().startNew(false)}
      >
        <Icon name="file-plus" />
      </button>
      <button
        type="button"
        class="ib ff"
        disabled={tree().preview()}
        title={t('files.newFolder')}
        data-probe="files.foot.newFolder"
        onClick={() => void tree().startNew(true)}
      >
        <Icon name="folder-plus" />
      </button>
    </>
  );
}

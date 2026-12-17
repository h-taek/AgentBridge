// 편집기 탭 머리 줄의 뷰어 전환 단추(spec/02 5.2절): .html·.htm 파일이면 보이고, 누르면 그 파일을 브라우저 탭 뷰어로 연다.
// 익스텐션의 `agentbridge.openHtmlViewer`(편집기 제목 줄 단추)와 같은 아이콘 자리·문구다. 반대 방향은 브라우저 탭의 소스 단추다.
import { Show } from 'solid-js';
import { t } from '../../i18n';
import { BrowserIcon } from './icons';
import { openFileInBrowser } from './open';

export const isHtmlFile = (path: string) => /\.html?$/i.test(path);

export function ViewerSwitch(props: { workspacePath: string | null; path: string }) {
  return (
    <Show when={props.workspacePath !== null && isHtmlFile(props.path)}>
      <span
        class="ib"
        role="button"
        title={t('browser.openViewer')}
        data-probe="tab.editor.viewer"
        onClick={() => openFileInBrowser(props.workspacePath!, props.path)}
      >
        <BrowserIcon name="preview" size={15} />
      </span>
    </Show>
  );
}

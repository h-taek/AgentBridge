import { readRef } from '../../core/ref';
import { startBrowserAgentEvents } from './agent/events';
import { startDialogEvents } from './agent/dialog';
// 브라우저 탭(계획 6절 D8, spec/02 6.3절). 주소창과 웹 페이지, 워크스페이스 HTML 뷰어. 탭은 주소만 되살린다(계획 4.2절).
import { t } from '../../i18n';
import { defineTabKind } from '../registry';
import { BrowserBody, type BrowserTabData } from './Body';
import { startPopups } from './popups';
import { fileTitle } from './viewerModel';
import { isFileAddress } from './address';

function hostOf(address: string): string {
  try {
    return new URL(address).host;
  } catch {
    return '';
  }
}

void startDialogEvents().catch(() => undefined);
startBrowserAgentEvents();
startPopups();

export default defineTabKind<BrowserTabData>({
  id: 'browser',
  icon: 'globe',
  // 워크스페이스 HTML은 지금 페이지의 파일 이름(spec/02 5.3절), 웹 페이지는 문서 제목, 없으면 호스트다.
  title: (tab) => {
    const { address, title } = tab.data;
    if (isFileAddress(address)) return fileTitle(address);
    return title?.trim() || hostOf(address) || t('browser.newTab');
  },
  Body: BrowserBody,
  serialize: (data) => ({ address: data.address }),
  restore: (json) => {
    const address = (json as { address?: unknown } | null)?.address;
    return typeof address === 'string' ? { address: isFileAddress(address) ? readRef(address) : address } : null;
  },
});

// 창을 앞에 두고 키보드 초점을 준다. 사용자가 다른 앱을 쓰고 있으면 백엔드가 아무 일도 하지 않는다.
import { call } from '../invoke';
import type { WindowId } from '../ui/windows';

export const raiseWindow = (id: WindowId): void => void call('window_focus', { id }).catch(() => undefined);

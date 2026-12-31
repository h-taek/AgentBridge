// 오른쪽 패널 '파일' 쪽(계획 6절 D4.1). 앱이 뜰 때 열린 워크스페이스의 작업 공간 뿌리를 백엔드에 알리기 시작한다
// (편집기 탭·검색 창의 파일 읽기도 이 알리기에 기댄다).
import { definePanel } from '../registry';
import { FilesFoot } from './Foot';
import { FilesBody } from './Panel';
import { startFileRoots } from './roots';

startFileRoots();

export default definePanel({ id: 'files', icon: 'files', Body: FilesBody, Foot: FilesFoot });

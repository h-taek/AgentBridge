// 이 문서(메인 웹뷰에 지금 떠 있는 페이지)의 세대. 백엔드는 메인 웹뷰에 새 문서가 들어설 때마다 세대를 올리고(`quit_generation`), 웹 페이지 웹뷰·
// 화면 스트림을 만드는 요청이 싣고 온 세대가 지금 것이 아니면 거절한다. 다시 로드되기 전 문서가 늦게 보낸 요청이 새 화면 위에 자원을 남기지 않게 한다.
import { call } from './invoke';

let generation: Promise<number> | null = null;

/** 이 문서의 세대. 처음 부를 때 한 번만 읽는다(앱 시작 때 불러 두므로 낡은 문서의 늦은 호출은 낡은 세대를 쥔다). 못 읽으면 어떤 요청도 받아들여지지 않는 값이다. */
export function documentGeneration(): Promise<number> {
  generation ??= call<number>('quit_generation').catch(() => -1);
  return generation;
}

// 세션이 어느 기기 것인가. 세션 id는 무작위라 기기를 붙이지 않고, 원격에서 온 답과 이벤트에서 만난 id를 적어 둔다.
import { LOCAL, type Device } from './ref';

const seen = new Map<string, Device>();
let place: (sessionId: string) => Device | undefined = () => undefined;

export const noteSession = (sessionId: string, device: Device): void => void seen.set(sessionId, device);
/** 목록을 받기 전의 세션(되살린 탭)이 어느 기기 것인지 화면 상태에서 찾는 길. */
export const setSessionPlace = (fn: typeof place): void => void (place = fn);
export const deviceOfSession = (sessionId: string): Device => seen.get(sessionId) ?? place(sessionId) ?? LOCAL;

// WebKit의 한글 입력. macOS 두벌식은 조합 이벤트 없이 첫 자모를 넣고, 그 뒤로는 '몇 번째 글자를 바꿔라'로 음절을 키운다(WebKit 274700).
// Monaco는 글자가 들어올 때마다 숨은 입력 칸을 '커서 앞 낱말'로 다시 쓴다. 낱말의 첫 글자에서 칸의 글이 짧아져 입력기가 기억한 자리가
// 어긋나면 첫 자모가 남는다('ㅇ안녕'). 그래서 한글을 치는 동안에는 칸을 그대로 둔다. 칸의 끝은 문서의 커서 앞 글과 늘 같다.
import { TextAreaInput } from 'monaco-editor/editor/browser/controller/editContext/textArea/textAreaEditContextInput.js';
import { winOf } from '../../../ui/windows';

const ENDS_IN_HANGUL = /[\u1100-\u11ff\u3131-\u318e\uac00-\ud7a3]$/;

export function keepFieldWhileTypingHangul(): void {
  const write = TextAreaInput.prototype.writeNativeTextAreaContent;
  TextAreaInput.prototype.writeNativeTextAreaContent = function (reason) {
    const typing = reason === 'selection changed' && winOf(this._textArea._actual).event?.type === 'input';
    if (typing && ENDS_IN_HANGUL.test(this._textArea.getValue())) return;
    write.call(this, reason);
  };
}

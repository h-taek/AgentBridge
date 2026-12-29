import * as vscode from 'vscode';
import { errorMessage, renderText, type MessageLanguage, type Text } from '@ergane/ui/messages';
import * as output from '../log/output';

/** VS Code의 표시 언어. core의 알림과 오류 문장을 이 언어로 만든다(spec/03 5.1절). */
export const displayLanguage = (): MessageLanguage => (/^ko\b/i.test(vscode.env.language ?? '') ? 'ko' : 'en');

export const sentence = (text: Text | undefined): string | undefined => renderText(displayLanguage(), text);

/** core 오류를 표시 언어의 문장으로 만든다. 문구가 없는 오류는 공통 문장으로 보이므로 원문을 로그에 남긴다. */
export function errorSentence(kind: string, raw: string, text?: Text): string {
  if (!text) output.warn(`${kind}: ${raw}`);
  return errorMessage(displayLanguage(), kind, text);
}

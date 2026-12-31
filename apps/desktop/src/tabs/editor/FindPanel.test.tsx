// 찾기 · 바꾸기 창(FindPanel.tsx): 창의 단추 · 입력 · 키가 Monaco의 찾기에 닿고, 그 결과가 창에 보인다.
import { afterEach, beforeAll, describe, expect, it } from 'vitest';
import { setLanguage } from '../../i18n';
import { createEditor, createFind, createModel, type Editor, type Find } from './monaco/setup';

beforeAll(() => setLanguage('ko'));

let editor: Editor;
let find: Find;
let host: HTMLElement;
afterEach(() => {
  editor.getModel()!.dispose();
  editor.dispose();
  host.remove();
});

const select = (startColumn: number, endColumn: number) => editor.setSelection({ startLineNumber: 1, endLineNumber: 1, startColumn, endColumn });

function open(doc: string, selection?: [number, number]): void {
  host = document.createElement('div');
  document.body.append(host);
  editor = createEditor(host, { model: createModel([doc]), wrap: false });
  if (selection) select(...selection);
  find = createFind(editor, host);
  find.open();
}

const one = <T extends Element>(selector: string) => host.querySelector<T>(selector)!;
const field = (name: '찾기' | '바꾸기') => one<HTMLInputElement>(`input[aria-label="${name}"]`);
const button = (name: string) => one<HTMLButtonElement>(`button[aria-label="${name}"]`);
const count = () => one('.fnd .n').textContent;
function type(name: '찾기' | '바꾸기', text: string): void {
  field(name).value = text;
  field(name).dispatchEvent(new InputEvent('input', { bubbles: true }));
}
function press(el: Element, key: string, keyCode: number, shiftKey = false): void {
  el.dispatchEvent(new KeyboardEvent('keydown', { key, code: key, keyCode, shiftKey, bubbles: true, cancelable: true }));
}
/** 고른 자리의 시작(0부터). */
const selected = () => editor.getSelection()!.startColumn - 1;

describe('find panel', () => {
  // 잡는 결함: 결과 수나 지금 몇 번째인지가 틀리게 보인다. 결과가 없는데 '결과 없음'이 안 뜬다.
  // 기대값 출처: 'ab ab ab'의 'ab'는 0 · 3 · 6의 세 곳이다. 문구는 목업 11의 '5개 중 1' · '결과 없음' 형식, 지금 자리가 결과가 아니면 VS Code의 '?'.
  it('shows the position among the matches, ? before the first jump, and no results', () => {
    open('ab ab ab');
    expect(count()).toBe('');
    type('찾기', 'ab');
    expect(count()).toBe('3개 중 ?');
    press(field('찾기'), 'Enter', 13);
    expect(count()).toBe('3개 중 1');
    type('찾기', 'abc');
    expect(count()).toBe('결과 없음');
  });

  // 잡는 결함: 붙어 있는 결과에서 앞 결과와 헷갈려 몇 번째인지가 '?'로 보인다.
  it('tells adjoining matches apart', () => {
    open('abab');
    type('찾기', 'ab');
    press(field('찾기'), 'Enter', 13);
    press(field('찾기'), 'Enter', 13);
    expect(count()).toBe('2개 중 2');
  });

  // 잡는 결함: 조건 단추가 다른 조건에 물려 있거나 눌러도 결과가 안 바뀐다.
  // 기대값 출처: 'a.b A.B aXb a.bc'를 손으로 센 값. 'a.b'는 대소문자 무시 3곳(a.b, A.B, a.bc의 a.b), 구분 2곳, 단어 단위 1곳, 정규식이면 aXb까지 3곳(단어 단위 해제, 구분 켬).
  it('wires case, whole-word and regexp buttons to their own conditions', () => {
    open('a.b A.B aXb a.bc');
    type('찾기', 'a.b');
    expect(count()).toBe('3개 중 ?');
    button('대/소문자 구분').click();
    expect(count()).toBe('2개 중 ?');
    button('단어 단위로').click();
    expect(count()).toBe('1개 중 ?');
    button('단어 단위로').click();
    button('정규식 사용').click();
    expect(count()).toBe('3개 중 ?');
  });

  // 잡는 결함: 새 창이 키를 넘기지 않아 Enter · Shift+Enter · Esc가 듣지 않는다.
  // 기대값 출처: 지금까지의 동작(Enter 다음, Shift+Enter 이전, Esc 닫고 편집기로 초점).
  it('moves with Enter and Shift+Enter and closes with Escape', () => {
    open('ab ab ab');
    type('찾기', 'ab');
    press(field('찾기'), 'Enter', 13);
    press(field('찾기'), 'Enter', 13);
    expect(selected()).toBe(3);
    press(field('찾기'), 'Enter', 13, true);
    expect(selected()).toBe(0);
    field('찾기').focus();
    press(field('찾기'), 'Escape', 27);
    expect(host.querySelector('.fnd')).toBeNull();
    expect(editor.hasTextFocus()).toBe(true);
  });

  // 잡는 결함: 창이 열린 채 글을 골라 ⌘F를 다시 누르면 입력 칸에 이전 글이 남는다.
  // 기대값 출처: 지금까지의 동작(고른 글이 찾는 글이 된다).
  it('takes the selected text when find is invoked again', () => {
    open('one two two', [1, 4]);
    expect(field('찾기').value).toBe('one');
    select(5, 8);
    find.open();
    expect(field('찾기').value).toBe('two');
    expect(count()).toBe('2개 중 1');
  });

  // 잡는 결함: 바꾸기 줄이 펴지지 않거나, 바꾸기 · 모두 바꾸기 · 바꿀 글 칸의 Enter가 물려 있지 않다. 바꾼 뒤 결과 수가 낡는다.
  // 기대값 출처: 'ab ab ab'에서 첫 결과 하나 바꾸면 'X ab ab', 다음 하나는 'X X ab', 남은 것을 모두 바꾸면 'X X X'.
  it('unfolds the replace row and replaces one match or all', () => {
    open('ab ab ab');
    expect(host.querySelector('input[aria-label="바꾸기"]')).toBeNull();
    button('바꾸기 설정/해제').click();
    type('찾기', 'ab');
    type('바꾸기', 'X');
    press(field('찾기'), 'Enter', 13);
    button('바꾸기').click();
    expect(editor.getValue()).toBe('X ab ab');
    press(field('바꾸기'), 'Enter', 13);
    expect(editor.getValue()).toBe('X X ab');
    button('모두 바꾸기').click();
    expect(editor.getValue()).toBe('X X X');
    expect(count()).toBe('결과 없음');
    // 바꿀 글 칸에 있다가 접으면 초점이 찾기 칸에 남는다(Esc가 계속 듣는다).
    field('바꾸기').focus();
    button('바꾸기 설정/해제').click();
    expect(document.activeElement).toBe(field('찾기'));
  });
});

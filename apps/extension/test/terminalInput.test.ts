import { strict as assert } from 'assert';
import { isUserInput } from '../src/views/terminalInput';

describe('isUserInput — 터미널이 스스로 내는 응답은 사용자 입력이 아니다', () => {
  const autoResponses: Array<[string, string]> = [
    ['포커스 들어옴', '\x1b[I'],
    ['포커스 나감', '\x1b[O'],
    ['커서 위치 답', '\x1b[24;80R'],
    ['장치 속성 답(주)', '\x1b[?1;2c'],
    ['장치 속성 답(보조)', '\x1b[>0;276;0c'],
    ['SGR 마우스 눌림', '\x1b[<0;12;5M'],
    ['SGR 마우스 뗌', '\x1b[<0;12;5m'],
    ['옛 방식 마우스 보고', '\x1b[M !#'],
    ['OSC 응답(BEL 끝)', '\x1b]11;rgb:1e1e/1e1e/1e1e\x07'],
    ['OSC 응답(ST 끝)', '\x1b]10;rgb:ffff/ffff/ffff\x1b\\'],
    ['응답만 여러 개 이어 붙은 덩어리', '\x1b[I\x1b[24;80R\x1b[?1;2c'],
  ];
  for (const [name, data] of autoResponses) {
    it(`${name}은 false`, () => assert.equal(isUserInput(data), false));
  }

  const userKeys: Array<[string, string]> = [
    ['일반 글자', 'a'],
    ['Enter', '\r'],
    ['Esc', '\x1b'],
    ['위 화살표', '\x1b[A'],
    ['아래 화살표', '\x1b[B'],
    ['오른쪽 화살표', '\x1b[C'],
    ['왼쪽 화살표', '\x1b[D'],
    ['Shift+Tab', '\x1b[Z'],
    ['붙여넣기 글', 'echo hello world\nsecond line'],
    ['괄호 붙여넣기', '\x1b[200~pasted text\x1b[201~'],
    ['한글', '승인'],
  ];
  for (const [name, data] of userKeys) {
    it(`${name}은 true`, () => assert.equal(isUserInput(data), true));
  }

  it('응답에 사용자 키가 섞이면 true', () => {
    assert.equal(isUserInput('\x1b[Iy'), true);
    assert.equal(isUserInput('y\x1b[I'), true);
  });

  it('빈 문자열은 false', () => assert.equal(isUserInput(''), false));
});

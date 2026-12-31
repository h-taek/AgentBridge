import { describe, expect, it, vi } from 'vitest';
import { AppError, sendText, toAppError, unpackTexts } from './invoke';

const { invoke } = vi.hoisted(() => ({ invoke: vi.fn() }));
vi.mock('@tauri-apps/api/core', () => ({ invoke }));

describe('toAppError', () => {
  // 잡는 결함: 백엔드 오류의 종류(kind)가 사라져 화면이 '도구 없음'·'충돌' 같은 분기를 못 한다.
  it('keeps kind and data of a backend error', () => {
    const e = toAppError({ kind: 'conflict', message: '파일이 바뀌었다', data: { diskVersion: 'v2' } });
    expect(e).toBeInstanceOf(AppError);
    expect([e.kind, e.data]).toEqual(['conflict', { diskVersion: 'v2' }]);
  });

  // 잡는 결함: 영어 화면에 백엔드의 국문이 그대로 뜨거나, 에이전트가 읽을 원문까지 화면 문장으로 바뀐다.
  it('says the error in the display language and keeps the original', () => {
    const coded = toAppError({ kind: 'invalid', message: '파일이 아니다: /a', text: { code: 'fs.not-file', args: { path: '/a' } } });
    expect([coded.message, coded.raw]).toEqual(['This isn’t a file: /a', '파일이 아니다: /a']);
    expect(toAppError({ kind: 'io', message: '안쪽 사정' }).message).toBe('Couldn’t complete the request. See the log for details.');
  });

  // 잡는 결함: Tauri가 보내는 문자열 오류('command not found' 등)가 undefined kind로 화면에 번진다.
  it('turns errors outside the backend format into unavailable', () => {
    expect(toAppError('Command nope not found').kind).toBe('unavailable');
    expect(toAppError(new Error('boom')).message).toBe('boom');
    expect(toAppError({ kind: 1, message: 'x' }).kind).toBe('unavailable');
  });
});

describe('unpackTexts', () => {
  // 잡는 결함: 글의 자리를 글자 수로 세어 한글 뒤의 글이 깨지거나, 파일 맨 앞의 BOM이 사라져 저장할 때 파일이 바뀐다. 형식은 백엔드의
  // `answer`(service/mod.rs)와 같아야 한다.
  it('puts the file texts back by byte size and keeps a BOM', () => {
    const head = new TextEncoder().encode('{"value":{"root":"/r","old":null,"new":null},"texts":[["old",9],["new",2]]}');
    const bytes = new Uint8Array([head.length, 0, 0, 0, ...head, 0xef, 0xbb, 0xbf, 0xea, 0xb0, 0x80, 0x22, 0x5c, 0x0a, 0x78, 0x0a]);
    expect(unpackTexts(bytes.buffer)).toEqual({ root: '/r', old: '\ufeff가"\\\n', new: 'x\n' });
  });
});

describe('sendText', () => {
  // 잡는 결함: 한글이 든 인자를 머리에 그대로 실어 보내기가 실패한다(머리에는 ASCII만 실을 수 있다). 형식은 백엔드의
  // `read_params`(service/mod.rs)와 같아야 한다.
  it('sends the text as bytes and the other arguments as an ASCII header', async () => {
    await sendText('fs_write_more', { id: 7 }, '가', '맥');
    const [command, bytes, { headers }] = invoke.mock.calls[0];
    expect([command, [...bytes]]).toEqual(['fs_write_more', [0xea, 0xb0, 0x80]]);
    expect(headers['ergane-args']).toBe('{"id":7,"device":"\\ub9e5"}');
  });
});

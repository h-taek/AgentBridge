import { describe, expect, it } from 'vitest';
import { classifyAddress, normalizePath, rootContaining } from './address';

const roots = ['/work/repo', '/work/extra'];
const classify = (text: string) => classifyAddress(text, roots, '/Users/me');

describe('classifyAddress', () => {
  // 잡는 결함: 워크스페이스 밖 파일(`..`로 빠져나가는 경로 포함)이나 HTML이 아닌 파일이 core 뷰어 서버로 열린다(spec/02 5.4절).
  it('opens only .html files inside a workspace root with core viewer', () => {
    expect(classify('/work/repo/docs/a.html')).toEqual({ kind: 'file', path: '/work/repo/docs/a.html', root: '/work/repo' });
    expect(classify('/work/extra/b.HTML')).toEqual({ kind: 'file', path: '/work/extra/b.HTML', root: '/work/extra' });
    expect(classify('/work/repo/a.htm')).toEqual({ kind: 'error', reason: 'notHtml' }); // core 뷰어는 .htm에 짚기 스크립트를 넣지 않는다
    expect(classify('file:///work/repo/a.html')).toMatchObject({ kind: 'file', path: '/work/repo/a.html' });
    expect(classify('~/x.html')).toEqual({ kind: 'error', reason: 'outside' }); // 홈이 뿌리 밖
    expect(classify('docs/a.html')).toEqual({ kind: 'file', path: '/work/repo/docs/a.html', root: '/work/repo' });
    expect(classify('/work/repo/../secret/a.html')).toEqual({ kind: 'error', reason: 'outside' });
    expect(classify('/work/repo-old/a.html')).toEqual({ kind: 'error', reason: 'outside' });
    expect(classify('/work/repo/notes.txt')).toEqual({ kind: 'error', reason: 'notHtml' });
    expect(classify('../a.html')).toEqual({ kind: 'error', reason: 'outside' });
  });

  // 잡는 결함: 호스트처럼 안 생긴 글이 웹 주소가 되어 탭이 엉뚱한 곳을 열거나, 로컬 개발 서버가 https로 열린다.
  it('treats host-like text as a web address and anything else as an error', () => {
    expect(classify('https://example.com/a?b=1')).toEqual({ kind: 'web', url: 'https://example.com/a?b=1' });
    expect(classify('example.com/docs')).toEqual({ kind: 'web', url: 'https://example.com/docs' });
    expect(classify('localhost:5173/settings')).toEqual({ kind: 'web', url: 'http://localhost:5173/settings' });
    expect(classify('127.0.0.1:8080')).toEqual({ kind: 'web', url: 'http://127.0.0.1:8080' });
    expect(classify('hello')).toEqual({ kind: 'error', reason: 'notAddress' });
    expect(classify('how to center a div')).toEqual({ kind: 'error', reason: 'notAddress' });
    expect(classify('  ')).toEqual({ kind: 'error', reason: 'empty' });
  });

  it('resolves ~ against the home folder', () => {
    expect(classifyAddress('~/repo/a.html', ['/Users/me/repo'], '/Users/me')).toMatchObject({ kind: 'file', path: '/Users/me/repo/a.html' });
    expect(classifyAddress('~/repo/a.html', ['/Users/me/repo'], null)).toEqual({ kind: 'error', reason: 'notAddress' });
  });
});

// 잡는 결함: 접두사만 같은 폴더(`/work/repo-old`)를 뿌리 안으로 보거나 더 깊은 뿌리 대신 얕은 뿌리를 고른다.
describe('path helpers', () => {
  it('normalizes dots and picks the deepest containing root', () => {
    expect(normalizePath('/a/./b/../c//d')).toBe('/a/c/d');
    expect(normalizePath('/../x')).toBe('/..');
    expect(rootContaining('/work/repo/sub/a.html', ['/work/repo', '/work/repo/sub'])).toBe('/work/repo/sub');
    expect(rootContaining('/work/repo-old/a.html', ['/work/repo'])).toBeNull();
  });
});

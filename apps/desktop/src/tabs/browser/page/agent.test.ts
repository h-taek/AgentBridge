import { beforeEach, describe, expect, it, vi } from 'vitest';
import { installAgent } from './agent';

type Agent = {
  read: (options?: { filter?: 'all' | 'interactive'; depth?: number; ref?: string; maxChars?: number }) => string;
  find: (query: string) => string;
  refOf: (el: Element) => string;
  fill: (ref: string, value: string | boolean) => string;
  point: (ref: string) => { x: number; y: number };
  drive: () => boolean;
  text: (maxChars?: number | null) => string;
};
const agent = () => (window as unknown as { __ab: Agent }).__ab;

beforeEach(() => {
  document.body.innerHTML = '';
  installAgent();
});

describe('agent world', () => {
  // 잡는 결함: 이름 없는 상자에 번호를 주거나 관찰한 역할·option 줄이 빠진다.
  it('reads the observed page without unnamed generic containers', () => {
    document.body.innerHTML = '<div id="mount"></div><h1>제목</h1><button>단추</button><div><span><input placeholder="찾기"></span></div><input id="check" type="checkbox"><label for="check">동의</label><select><option value="a" selected>가</option><option value="b">나</option></select><img alt="그림"><pre id="log"></pre>';
    expect(agent().read()).toBe(`heading "제목" [ref_1] level=1\nbutton "단추" [ref_2]\ntextbox "찾기" [ref_3] type="text"\ncheckbox "동의" [ref_4] type="checkbox" unchecked\nlabel [ref_5]\ncombobox [ref_6]\n option "가" (selected) value="a"\n option "나" value="b"\nimage "그림" [ref_7]\nViewport: ${window.innerWidth}x${window.innerHeight}`);
    expect(agent().refOf(document.getElementById('mount')!)).toBe('ref_8');
  });
  // 잡는 결함: 렌더된 본문의 줄바꿈과 숨김 처리를 무시하고 textContent를 읽는다.
  it('prefers rendered innerText for page text', () => {
    document.body.innerHTML = '<main><p>첫 문단</p><p hidden>숨김</p><p>둘째 문단</p></main>';
    const main = document.querySelector('main')!;
    Object.defineProperty(main, 'innerText', { configurable: true, value: '첫 문단\n\n둘째 문단' });
    expect(agent().text()).toBe('첫 문단\n\n둘째 문단');
    expect(agent().text(null)).toBe('첫 문단\n\n둘째 문단');
    expect(agent().text(4)).toBe('첫 문단');
  });
  // 잡는 결함: innerText가 없는 환경에서 본문을 읽지 못한다.
  it('falls back to textContent when innerText is unavailable', () => {
    document.body.innerHTML = '<article>본문<script>무시</script></article>';
    expect(agent().text()).toBe('본문');
  });
  // 잡는 결함: 앞에 새 요소가 들어오면 이미 발급된 번호가 바뀐다.
  it('keeps references after insertion', () => {
    document.body.innerHTML = '<button>기존</button>';
    const first = agent().read({ filter: 'interactive' });
    document.body.insertAdjacentHTML('afterbegin', '<button>새것</button>');
    expect(first).toContain('button "기존" [ref_1]');
    expect(agent().read({ filter: 'interactive' })).toContain('button "기존" [ref_1]');
    expect(agent().read({ filter: 'interactive' })).toContain('button "새것" [ref_2]');
  });
  // 잡는 결함: 글자 제한 때문에 출력하지 않은 요소가 먼저 번호를 차지한다.
  it('assigns references only to rows that fit', () => {
    document.body.innerHTML = '<button>첫째</button><button>둘째</button>';
    const result = agent().read({ filter: 'interactive', maxChars: 53 });
    expect(result).toContain('button \"첫째\" [ref_1]');
    expect(result).not.toContain('button \"둘째\"');
    expect(agent().refOf(document.querySelectorAll('button')[1])).toBe('ref_2');
  });
  // 잡는 결함: 새 문서의 번호가 이전 문서에서 이어진다.
  it('restarts references on installation', () => {
    agent().refOf(document.body);
    agent().refOf(document.documentElement);
    installAgent();
    expect(agent().refOf(document.body)).toBe('ref_1');
  });
  // 잡는 결함: 삭제되거나 없는 번호를 조용히 사용한다.
  it('reports an unavailable reference', () => {
    const el = document.createElement('button');
    document.body.append(el);
    const ref = agent().refOf(el);
    el.remove();
    expect(() => agent().point(ref)).toThrow('ref_1 요소가 없다. 페이지가 바뀌었거나 다른 탭의 번호다. browser read로 다시 읽는다.');
  });
  // 잡는 결함: 겹치는 요소와 질문한 역할의 컨트롤이 나머지보다 뒤에 나온다.
  it('orders matches, requested roles and other controls', () => {
    document.body.innerHTML = '<input placeholder="검색"><button>다른 것</button><p>도움말</p><button>도움말</button>';
    const result = agent().find('도움말 button').split('\n');
    expect(result[0]).toBe('질문과 낱말이 겹치는 요소 3개, 그다음 물어본 종류이거나 화면에 보이는 컨트롤:');
    expect(result.slice(1).map((s) => s.split(' ')[0])).toEqual(['button', 'generic', 'button', 'textbox']);
  });
  // 잡는 결함: 찾기 결과의 긴 이름이 60자를 넘어 그대로 노출된다.
  it('truncates long find names', () => {
    document.body.innerHTML = `<p>${'가'.repeat(65)}</p>`;
    expect(agent().find('가')).toContain(`"${'가'.repeat(60)}…"`);
  });
  // 잡는 결함: 텍스트 입력이 페이지에 input과 change를 알리지 않는다.
  it('fills text and emits events', () => {
    document.body.innerHTML = '<input placeholder="이름">';
    const el = document.querySelector('input')!;
    const events: string[] = [];
    el.addEventListener('input', () => events.push('input'));
    el.addEventListener('change', () => events.push('change'));
    expect(agent().fill(agent().refOf(el), '홍길동')).toBe('ref_1에 "홍길동"을 넣었다.');
    expect(el.value).toBe('홍길동');
    expect(events).toEqual(['input', 'change']);
  });
  // 잡는 결함: 체크 칸을 프로퍼티만 바꾸어 클릭 동작을 빠뜨린다.
  it('changes a checkbox by clicking it', () => {
    document.body.innerHTML = '<input type="checkbox">';
    const el = document.querySelector('input')!;
    const click = vi.fn();
    el.addEventListener('click', click);
    expect(agent().fill(agent().refOf(el), true)).toBe('ref_1 체크 칸을 켰다(전: 꺼짐).');
    expect(el.checked).toBe(true);
    expect(click).toHaveBeenCalledOnce();
  });
  // 잡는 결함: 선택 칸에서 보이는 글자로 항목을 고르지 못한다.
  it('selects by visible text and emits events', () => {
    document.body.innerHTML = '<select><option value="a">가</option><option value="b">나</option></select>';
    const el = document.querySelector('select')!;
    const events: string[] = [];
    el.addEventListener('input', () => events.push('input'));
    el.addEventListener('change', () => events.push('change'));
    expect(agent().fill(agent().refOf(el), '나')).toBe('ref_1에서 "나"를 선택했다.');
    expect(el.value).toBe('b');
    expect(events).toEqual(['input', 'change']);
  });
  // 잡는 결함: fill 결과에서 받침이 없는 값에도 을을 붙인다.
  it('uses the correct particle for filled and selected values', () => {
    document.body.innerHTML = '<input><select><option>바나나</option><option>사과즙</option></select>';
    const input = agent().refOf(document.querySelector('input')!);
    const select = agent().refOf(document.querySelector('select')!);
    expect(agent().fill(input, '사과')).toBe('ref_1에 "사과"를 넣었다.');
    expect(agent().fill(input, '사과즙')).toBe('ref_1에 "사과즙"을 넣었다.');
    expect(agent().fill(select, '바나나')).toBe('ref_2에서 "바나나"를 선택했다.');
    expect(agent().fill(select, '사과즙')).toBe('ref_2에서 "사과즙"을 선택했다.');
  });
  // 잡는 결함: 페이지 기록이 JSON 문자열 그대로 앱에 전달된다.
  it('forwards a parsed record', () => {
    const postMessage = vi.fn();
    Object.defineProperty(window, 'webkit', { configurable: true, value: { messageHandlers: { ergane: { postMessage } } } });
    document.dispatchEvent(new CustomEvent('ergane-rec', { detail: '{"kind":"console","text":"안녕"}' }));
    expect(postMessage).toHaveBeenCalledWith({ type: 'rec', rec: { kind: 'console', text: '안녕' } });
    delete (window as unknown as { webkit?: unknown }).webkit;
  });
});

describe('초점 없는 페이지의 focus · blur', () => {
  // WebKit은 초점 없는 페이지에서 focusin · focusout만 보낸다.
  const move = (el: Element, type: 'focusin' | 'focusout') => el.dispatchEvent(new FocusEvent(type, { bubbles: true, composed: true }));
  const heard = (el: Element) => {
    const seen: string[] = [];
    for (const type of ['focus', 'blur']) el.addEventListener(type, () => seen.push(type));
    return seen;
  };

  // 잡는 결함: 에이전트가 누른 칸에서 초점을 받을 때 여는 것(달력 · 자동 완성)과 떠날 때 하는 검사가 돌지 않는다. 나중에 사용자가 그
  // 칸을 누르면 focus가 두 번 와서 열렸던 것이 도로 닫힌다. 에이전트가 다루지 않은 사용자의 페이지에까지 가짜 이벤트를 보낸다.
  it('fills them once after the agent drove the page', () => {
    vi.spyOn(document, 'hasFocus').mockReturnValue(false);
    document.body.innerHTML = '<input id="a"><input id="b">';
    const a = document.getElementById('a')!, b = document.getElementById('b')!;
    const onA = heard(a), onB = heard(b);
    move(a, 'focusin'); move(a, 'focusout');
    expect(onA).toEqual([]);
    agent().drive();
    move(a, 'focusin'); move(a, 'focusout'); move(b, 'focusin');
    expect(onA).toEqual(['focus', 'blur']);
    b.focus(); // 사용자가 눌러 온 진짜 focus
    expect(onB).toEqual(['focus']);
  });
});

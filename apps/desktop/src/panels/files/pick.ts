// 파일을 한 번 눌렀을 때 탭으로 여는 대신 받아 갈 화면. 코드 그래프가 열려 있는 동안 쓴다(spec/02 6.13절).
let picker: ((path: string) => boolean) | null = null;

/** `fn`은 받았으면 참을 돌려준다. 돌려준 함수로 놓는다. */
export function takeFileClicks(fn: (path: string) => boolean): () => void {
  picker = fn;
  return () => {
    if (picker === fn) picker = null;
  };
}

export const pickFile = (path: string): boolean => picker?.(path) ?? false;

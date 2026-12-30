// 표의 일꾼: 큰 문서의 훑기 · 찾기 · 바꾸기를 화면과 따로 돌린다.
import { run, type Job } from './work';

self.onmessage = ({ data }: MessageEvent<{ id: number; job: Job }>) => {
  try {
    self.postMessage({ id: data.id, result: run(data.job) });
  } catch (e) {
    self.postMessage({ id: data.id, error: e instanceof Error ? e.message : String(e) });
  }
};

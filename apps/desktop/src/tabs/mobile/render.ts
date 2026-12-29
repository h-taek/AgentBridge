// 받은 화면을 canvas에 그린다. iOS는 JPEG 한 장씩(`createImageBitmap`), Android는 H.264(Annex-B)를 WebCodecs `VideoDecoder`로 푼다.
// 그리는 일이 밀리면 중간 화면은 건너뛰고 가장 새 것만 그린다. 이 파일은 브라우저 API(VideoDecoder 등)를 직접 써서 jsdom에서 시험하지 않는다.
import { avcCodecString } from './model';

/** scrcpy 서버가 내는 H.264 프로파일의 기본값(SPS에서 못 읽을 때). */
const FALLBACK_CODEC = 'avc1.640028';
/** 디코더 대기열이 이 이상 쌓이면 따라잡지 못하는 것이라 다음 키 프레임까지 버린다. */
const MAX_DECODE_QUEUE = 8;

export interface RendererEvents {
  /** 첫 화면(또는 크기가 바뀐 화면)이 그려졌다. */
  onFrame(width: number, height: number): void;
  onError(message: string): void;
}

export function hasWebCodecs(): boolean {
  return 'VideoDecoder' in globalThis && 'EncodedVideoChunk' in globalThis;
}

export class FrameRenderer {
  private ctx: CanvasRenderingContext2D | null;
  private busy = false;
  private pending: Uint8Array | null = null;
  private disposed = false;

  private decoder: VideoDecoder | null = null;
  private config: Uint8Array | null = null;
  private waitingForKey = true;
  private timestamp = 0;

  constructor(
    private canvas: HTMLCanvasElement,
    private events: RendererEvents,
  ) {
    this.ctx = canvas.getContext('2d');
  }

  /** iOS: JPEG 한 장. 그리는 중이면 가장 새 것 하나만 남긴다. */
  jpeg(bytes: Uint8Array): void {
    this.pending = bytes;
    if (!this.busy) void this.drainJpeg();
  }

  private async drainJpeg(): Promise<void> {
    this.busy = true;
    while (this.pending && !this.disposed) {
      const bytes = this.pending;
      this.pending = null;
      try {
        const bitmap = await createImageBitmap(new Blob([bytes as BlobPart], { type: 'image/jpeg' }));
        if (!this.disposed) this.draw(bitmap, bitmap.width, bitmap.height);
        bitmap.close();
      } catch (e) {
        this.events.onError(e instanceof Error ? e.message : String(e));
      }
    }
    this.busy = false;
  }

  /** Android: SPS/PPS. 코덱이 바뀌었거나 아직 안 풀었으면 디코더를 (다시) 설정한다. */
  h264Config(bytes: Uint8Array): void {
    this.config = bytes;
    const codec = avcCodecString(bytes) ?? FALLBACK_CODEC;
    try {
      if (!this.decoder) {
        this.decoder = new VideoDecoder({
          output: (frame) => {
            if (!this.disposed) this.draw(frame, frame.displayWidth, frame.displayHeight);
            frame.close();
          },
          error: (e) => this.events.onError(e.message),
        });
      } else if (this.decoder.state === 'configured') {
        this.decoder.reset();
      }
      // Annex-B는 description 없이 SPS/PPS를 첫 키 프레임 앞에 붙여 준다.
      this.decoder.configure({ codec, optimizeForLatency: true });
      this.waitingForKey = true;
    } catch (e) {
      this.events.onError(e instanceof Error ? e.message : String(e));
    }
  }

  h264Frame(key: boolean, bytes: Uint8Array): void {
    const decoder = this.decoder;
    if (!decoder || decoder.state !== 'configured') return;
    if (this.waitingForKey && !key) return;
    if (!key && decoder.decodeQueueSize >= MAX_DECODE_QUEUE) {
      this.waitingForKey = true;
      return;
    }
    let data = bytes;
    if (key && this.config) {
      data = new Uint8Array(this.config.length + bytes.length);
      data.set(this.config, 0);
      data.set(bytes, this.config.length);
    }
    this.waitingForKey = false;
    try {
      this.timestamp += 1;
      decoder.decode(new EncodedVideoChunk({ type: key ? 'key' : 'delta', timestamp: this.timestamp, data }));
    } catch (e) {
      this.events.onError(e instanceof Error ? e.message : String(e));
    }
  }

  private draw(source: CanvasImageSource, width: number, height: number): void {
    const canvas = this.canvas;
    if (!this.ctx) return;
    const resized = canvas.width !== width || canvas.height !== height;
    if (resized) {
      canvas.width = width;
      canvas.height = height;
    }
    this.ctx.drawImage(source, 0, 0);
    if (resized || !this.drewOnce) {
      this.drewOnce = true;
      this.events.onFrame(width, height);
    }
  }

  private drewOnce = false;

  dispose(): void {
    this.disposed = true;
    this.pending = null;
    if (this.decoder && this.decoder.state !== 'closed') this.decoder.close();
    this.decoder = null;
    this.config = null;
  }
}

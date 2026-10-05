/**
 * Mission 20 — voiceover recording. Platform-gated and fully injectable:
 * every browser API (`getUserMedia`, `MediaRecorder`) goes through `deps`,
 * so Node tests run the whole flow against fakes and real browsers are
 * probed at runtime. Nothing here touches project state — the caller
 * imports the finished Blob as an asset (see BrowserPanel wiring).
 */

export interface VoiceoverConstraints {
  /** Echo cancellation (default true). */
  echoCancellation?: boolean;
  /** Noise suppression (default true). */
  noiseSuppression?: boolean;
}

export interface MediaRecorderLike {
  readonly state: string;
  readonly mimeType: string;
  ondataavailable: ((event: { data: VoiceoverBlobPart }) => void) | null;
  onstop: (() => void) | null;
  start(): void;
  stop(): void;
}

export type VoiceoverBlobPart = Blob | ArrayBuffer | Uint8Array | string;

export interface VoiceoverDeps {
  hasMediaDevices?: () => boolean;
  getUserMedia?: (constraints: { audio: VoiceoverConstraints | boolean }) => Promise<MediaStreamLike>;
  createRecorder?: (stream: MediaStreamLike, mimeType: string) => MediaRecorderLike;
  createBlob?: (parts: VoiceoverBlobPart[], mimeType: string) => Blob;
  now?: () => number;
}

export interface MediaStreamLike {
  getTracks(): Array<{ stop(): void }>;
}

export interface VoiceoverTake {
  blob: Blob;
  mimeType: string;
  /** Recorder-reported wall duration in milliseconds. */
  durationMs: number;
}

/** Preferred container, first supported wins (checked at record time). */
export const VOICEOVER_MIME_CANDIDATES = [
  "audio/webm;codecs=opus",
  "audio/webm",
  "audio/mp4",
];

/**
 * True only when the current platform can record (secure context with
 * media devices AND a recording container). Never throws.
 */
export function isVoiceoverSupported(deps: VoiceoverDeps = {}): boolean {
  try {
    const hasDevices = deps.hasMediaDevices
      ?? (() => typeof (globalThis as unknown as { navigator?: unknown }).navigator !== "undefined"
        && !!(globalThis as unknown as { navigator: { mediaDevices?: unknown } }).navigator.mediaDevices);
    if (!hasDevices()) return false;
    if (deps.createRecorder && deps.getUserMedia) return true;
    const g = globalThis as unknown as {
      MediaRecorder?: unknown;
      navigator?: { mediaDevices?: { getUserMedia?: unknown } };
    };
    const MR = g.MediaRecorder as
      | (new (...args: never[]) => unknown) & { isTypeSupported?: (mime: string) => boolean }
      | undefined;
    if (typeof MR !== "function") return false;
    if (typeof g.navigator?.mediaDevices?.getUserMedia !== "function") return false;
    if (typeof MR.isTypeSupported === "function") {
      const check = MR.isTypeSupported.bind(MR);
      return VOICEOVER_MIME_CANDIDATES.some((mime) => {
        try {
          return check(mime) === true;
        } catch {
          return false;
        }
      });
    }
    return true;
  } catch {
    return false;
  }
}

function pickMimeType(
  isSupported: ((mime: string) => boolean) | undefined,
): string {
  if (typeof isSupported === "function") {
    for (const mime of VOICEOVER_MIME_CANDIDATES) {
      try {
        if (isSupported(mime)) return mime;
      } catch {
        // Try the next candidate.
      }
    }
  }
  return VOICEOVER_MIME_CANDIDATES[0];
}

export interface VoiceoverRecorder {
  readonly mimeType: string;
  readonly state: string;
  start(): Promise<void>;
  /** Stop and resolve with the finished take (rejects when idle). */
  stop(): Promise<VoiceoverTake>;
  /** Release microphone tracks (idempotent). */
  dispose(): void;
}

/**
 * Arm a voiceover take (asks for the microphone on `start`, not before).
 * Throws when the platform cannot record — callers gate on
 * `isVoiceoverSupported()` first.
 */
export function createVoiceoverRecorder(deps: VoiceoverDeps = {}): VoiceoverRecorder {
  const g = globalThis as unknown as {
    MediaRecorder?: new (stream: MediaStreamLike, opts: { mimeType: string }) => MediaRecorderLike
      & { isTypeSupported?: unknown };
    navigator?: { mediaDevices?: { getUserMedia: (c: { audio: VoiceoverConstraints | boolean }) => Promise<MediaStreamLike> } };
  };
  const getUserMedia = deps.getUserMedia
    ?? (() => {
      const fn = g.navigator?.mediaDevices?.getUserMedia;
      if (typeof fn !== "function") throw new Error("microphone capture is unavailable on this platform");
      return fn.call(g.navigator?.mediaDevices, { audio: true });
    });
  const createBlob = deps.createBlob
    ?? ((parts: VoiceoverBlobPart[], mimeType: string) => new Blob(parts as BlobPart[], { type: mimeType }));
  const now = deps.now ?? (() => Date.now());

  let stream: MediaStreamLike | null = null;
  let recorder: MediaRecorderLike | null = null;
  let chunks: VoiceoverBlobPart[] = [];
  let startedAt = 0;
  let mimeType = VOICEOVER_MIME_CANDIDATES[0];
  let stopResolve: ((take: VoiceoverTake) => void) | null = null;
  let stopReject: ((error: Error) => void) | null = null;

  function releaseStream(): void {
    if (!stream) return;
    try {
      for (const track of stream.getTracks()) {
        try {
          track.stop();
        } catch {
          // Ignore per-track teardown failures.
        }
      }
    } finally {
      stream = null;
    }
  }

  return {
    get mimeType() {
      return mimeType;
    },
    get state() {
      return recorder?.state ?? "inactive";
    },
    async start(): Promise<void> {
      if (recorder) throw new Error("voiceover already recording");
      const isSupported = (globalThis as unknown as {
        MediaRecorder?: { isTypeSupported?: (mime: string) => boolean };
      }).MediaRecorder?.isTypeSupported?.bind(
        (globalThis as unknown as { MediaRecorder?: unknown }).MediaRecorder,
      );
      mimeType = pickMimeType(isSupported);
      stream = await getUserMedia({ audio: true });
      chunks = [];
      try {
        recorder = deps.createRecorder
          ? deps.createRecorder(stream, mimeType)
          : new (g.MediaRecorder as new (s: MediaStreamLike, o: { mimeType: string }) => MediaRecorderLike)(
            stream,
            { mimeType },
          );
      } catch (error) {
        releaseStream();
        throw error instanceof Error ? error : new Error(String(error));
      }
      recorder.ondataavailable = (event: { data: VoiceoverBlobPart }) => {
        if (event.data) chunks.push(event.data);
      };
      recorder.onstop = () => {
        const take: VoiceoverTake = {
          blob: createBlob(chunks, mimeType),
          mimeType,
          durationMs: Math.max(0, now() - startedAt),
        };
        chunks = [];
        releaseStream();
        recorder = null;
        stopResolve?.(take);
        stopResolve = null;
        stopReject = null;
      };
      startedAt = now();
      recorder.start();
    },
    stop(): Promise<VoiceoverTake> {
      if (!recorder) return Promise.reject(new Error("voiceover is not recording"));
      return new Promise<VoiceoverTake>((resolve, reject) => {
        stopResolve = resolve;
        stopReject = reject;
        try {
          (recorder as MediaRecorderLike).stop();
        } catch (error) {
          stopResolve = null;
          stopReject = null;
          reject(error instanceof Error ? error : new Error(String(error)));
        }
      });
    },
    dispose(): void {
      try {
        if (recorder && recorder.state !== "inactive") {
          try {
            recorder.stop();
          } catch {
            // Ignore: tearing down anyway.
          }
          stopReject?.(new Error("voiceover disposed"));
          stopResolve = null;
          stopReject = null;
        }
      } finally {
        recorder = null;
        releaseStream();
      }
    },
  };
}

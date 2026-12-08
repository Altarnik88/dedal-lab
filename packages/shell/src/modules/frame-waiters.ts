// Message waiters for preview frames: keyed by the frame element, not its window, because a frame
// made before it is attached has no window yet; readiness is remembered on the frame itself.

export interface FrameLike {
  readonly contentWindow: unknown;
  dataset: Record<string, string | undefined>;
}

export interface FrameWaiters<F extends FrameLike> {
  /** One message of `type` (and `id`) from `frame`; null after `ms`. */
  wait(frame: F, type: string, id?: string, ms?: number): Promise<Record<string, unknown> | null>;
  /** Hand a message to its waiters; `ed-ready` also marks the sending frame ready. */
  dispatch(source: unknown, data: Record<string, unknown>, frames: Iterable<F>): void;
}

export function frameWaiters<F extends FrameLike>(): FrameWaiters<F> {
  const waiting: { frame: F; type: string; id?: string; done: (data: Record<string, unknown>) => void }[] = [];
  return {
    wait(frame, type, id, ms = 9000) {
      return new Promise((resolve) => {
        const entry = { frame, type, ...(id ? { id } : {}), done: (data: Record<string, unknown>) => { clearTimeout(timer); resolve(data); } };
        const timer = setTimeout(() => {
          const at = waiting.indexOf(entry);
          if (at >= 0) waiting.splice(at, 1);
          resolve(null);
        }, ms);
        waiting.push(entry);
      });
    },
    dispatch(source, data, frames) {
      if (data.type === "ed-ready") for (const frame of frames) if (frame.contentWindow === source) frame.dataset.ready = "1";
      for (let index = waiting.length - 1; index >= 0; index -= 1) {
        const entry = waiting[index]!;
        if (entry.frame.contentWindow === source && entry.type === data.type && (entry.id === undefined || entry.id === data.id)) {
          waiting.splice(index, 1);
          entry.done(data);
        }
      }
    },
  };
}

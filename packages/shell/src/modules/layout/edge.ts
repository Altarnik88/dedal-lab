// Photo edge handle on the canvas (ux-spec §2): drag the edge of the photo, the split snaps to the
// nearest column step; ←/→ one step, Shift two, Home/End the ends. While it is held or focused
// the column guide of the breakpoint is drawn over the row.
import type { Breakpoint } from "./model.ts";

export interface RowBox { x: number; width: number; gap: number }
export interface SplitRange { cols: number; min: number; max: number }

export function splitRange(bp: Breakpoint): SplitRange {
  return bp === "phone" ? { cols: 4, min: 1, max: 3 } : { cols: 12, min: 3, max: 9 };
}

/** Column count left of a pointer at `px` (frame coordinates), snapped to a step of the range. */
export function snapSplit(px: number, row: RowBox, range: SplitRange): number {
  const col = (row.width - row.gap * (range.cols - 1)) / range.cols;
  const raw = (px - row.x + row.gap / 2) / (col + row.gap);
  return Math.min(range.max, Math.max(range.min, Math.round(raw)));
}

/** Frame x of the edge after `split` columns: the end of the photo span. */
export function edgeX(split: number, row: RowBox, range: SplitRange): number {
  const col = (row.width - row.gap * (range.cols - 1)) / range.cols;
  return row.x + split * col + (split - 1) * row.gap + row.gap / 2;
}

/** Keyboard step of the handle, or null when the key is not one of its keys. */
export function keyStep(key: string, shift: boolean, value: number, range: SplitRange): number | null {
  const by = shift ? 2 : 1;
  const clamp = (next: number) => Math.min(range.max, Math.max(range.min, next));
  // Above the range is the phone's Stack (4 of 4): it cannot grow, and one step left is 3 of 4.
  if (key === "ArrowRight" || key === "ArrowUp") return value >= range.max ? null : clamp(value + by);
  if (key === "ArrowLeft" || key === "ArrowDown") return clamp(value - by);
  if (key === "Home") return range.min;
  if (key === "End") return range.max;
  return null;
}

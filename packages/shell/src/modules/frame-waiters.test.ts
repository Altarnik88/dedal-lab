import { describe, expect, it } from "vitest";
import { frameWaiters, type FrameLike } from "./frame-waiters.ts";

const frame = (): FrameLike & { contentWindow: object | null } => ({ contentWindow: null, dataset: {} });

describe("frame waiters", () => {
  it("a waiter made before the frame is attached still gets the answer", async () => {
    const waiters = frameWaiters<ReturnType<typeof frame>>();
    const desk = frame();
    const answer = waiters.wait(desk, "ed-facts", "g1", 500);
    desk.contentWindow = {};
    waiters.dispatch(desk.contentWindow, { type: "ed-facts", id: "g1" }, [desk]);
    expect(await answer).toEqual({ type: "ed-facts", id: "g1" });
  });

  it("ed-ready that arrives before anyone waits is remembered on the frame (R3-W3: 1440 frame at 390 waited 9 s)", () => {
    const waiters = frameWaiters<ReturnType<typeof frame>>();
    const desk = frame();
    desk.contentWindow = {};
    desk.dataset.ready = "0";
    waiters.dispatch(desk.contentWindow, { type: "ed-ready" }, [desk]);
    expect(desk.dataset.ready).toBe("1");
  });

  it("answers from another frame or another id do not resolve the waiter", async () => {
    const waiters = frameWaiters<ReturnType<typeof frame>>();
    const desk = frame();
    const phone = frame();
    desk.contentWindow = {};
    phone.contentWindow = {};
    const answer = waiters.wait(desk, "ed-facts", "g2", 50);
    waiters.dispatch(phone.contentWindow, { type: "ed-facts", id: "g2" }, [desk, phone]);
    waiters.dispatch(desk.contentWindow, { type: "ed-facts", id: "g1" }, [desk, phone]);
    expect(await answer).toBeNull();
  });
});

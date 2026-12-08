import { describe, expect, it } from "vitest";
import { contrast, contrastVerdict, formatRatio, parseVideo, rejectedVideo } from "./article-color.ts";
import { setLocale, t } from "../i18n.ts";

describe("article color and video", () => {
  it("art_p08_free_color_hint_is_2_2", () => {
    const ratio = contrast("#8FB3D9", "#FFFFFF"); // ua-allow: test input for a light free colour
    expect(ratio).toBeGreaterThan(2.1);
    expect(ratio).toBeLessThan(2.4);
    setLocale("ru");
    expect(formatRatio(ratio)).toBe("2,2 : 1");
    setLocale("en");
    expect(formatRatio(ratio)).toBe("2.2 : 1");
    expect(contrastVerdict(ratio).text).toBe(t("ed.hard-to-read-you-can-apply-it-but-think-"));
  });

  it("brass_text_on_white_is_outside_the_set", () => {
    const ratio = contrast("#C89B3C", "#FFFFFF");
    expect(ratio).toBeLessThan(3);
    expect(contrastVerdict(ratio).state).toBe("bad");
  });

  it("art_p05_parses_three_hosts_and_rejects_vimeo", () => {
    expect(parseVideo("https://rutube.ru/video/0123456789abcdef0123456789abcdef/")?.provider).toBe("rutube");
    expect(parseVideo("https://www.youtube.com/watch?v=dQw4w9WgXcQ")?.id).toBe("dQw4w9WgXcQ");
    expect(parseVideo("https://vk.com/video-123_456")?.id).toBe("-123_456");
    expect(parseVideo("https://vimeo.com/123456")).toBeNull();
    expect(rejectedVideo("https://vimeo.com/123456")).toBe(true);
  });
});

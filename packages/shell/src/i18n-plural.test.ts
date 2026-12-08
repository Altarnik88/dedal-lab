import { afterEach, describe, expect, it } from "vitest";
import { setLocale, tn } from "./i18n.ts";

describe("counted phrases", () => {
  afterEach(() => setLocale("en"));

  it("uses one and many forms in English", () => {
    setLocale("en");
    expect(tn("shop.waiting", 1)).toBe("1 new order is waiting");
    expect(tn("shop.waiting", 3)).toBe("3 new orders are waiting");
  });

  it("uses one, few and many forms in Russian", () => {
    setLocale("ru");
    expect(tn("shop.products", 1)).toBe("товар");
    expect(tn("shop.products", 3)).toBe("товара");
    expect(tn("shop.products", 36)).toBe("товаров");
    expect(tn("shop.waiting", 21)).toBe("21 новый заказ ждёт");
  });
});

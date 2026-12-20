import { test, expect } from "@playwright/test";
import { localizeDateFilters } from "../src/lib/searchQuery";

test("local date filters become UTC epoch bounds for the backend", () => {
  const converted = localizeDateFilters('report from:2026-03-15 to:2026-03-15 source:mic');
  const match = converted.match(/fromts:(\d+) tots:(\d+)/);
  expect(match).not.toBeNull();
  const from = new Date(Number(match?.[1]) * 1000);
  const to = new Date(Number(match?.[2]) * 1000);
  expect([from.getFullYear(), from.getMonth() + 1, from.getDate()]).toEqual([2026, 3, 15]);
  expect([from.getHours(), from.getMinutes(), from.getSeconds()]).toEqual([0, 0, 0]);
  expect([to.getFullYear(), to.getMonth() + 1, to.getDate()]).toEqual([2026, 3, 15]);
  expect([to.getHours(), to.getMinutes(), to.getSeconds()]).toEqual([23, 59, 59]);
  expect(localizeDateFilters("from:2026-02-31")).toBe("from:2026-02-31");
});

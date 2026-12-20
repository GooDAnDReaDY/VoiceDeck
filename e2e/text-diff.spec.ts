import { test, expect } from "@playwright/test";
import { diffTranscripts } from "../src/lib/textDiff";

function changedWords(tokens: { text: string; changed: boolean }[]): string[] {
  return tokens.filter((token) => token.changed).map((token) => token.text.trim()).filter(Boolean);
}

test("diff ignores whitespace and counts one replacement as one change", () => {
  expect(diffTranscripts("", "").changes).toBe(0);
  expect(diffTranscripts("hello ", "hello").changes).toBe(0);
  expect(diffTranscripts("a\nb", "a b").changes).toBe(0);
  const one = diffTranscripts("alpha beta gamma delta", "alpha beta epsilon delta");
  expect(one.changes).toBe(1);
  expect(changedWords(one.left)).toEqual(["gamma"]);
  expect(changedWords(one.right)).toEqual(["epsilon"]);
});

test("diff handles insertion, deletion and CJK characters", () => {
  const insertion = diffTranscripts("alpha beta", "alpha new beta");
  expect(insertion.changes).toBe(1);
  expect(changedWords(insertion.right)).toEqual(["new"]);
  const deletion = diffTranscripts("alpha old beta", "alpha beta");
  expect(deletion.changes).toBe(1);
  expect(changedWords(deletion.left)).toEqual(["old"]);
  const cjk = diffTranscripts("你好世界", "你好世道");
  expect(cjk.changes).toBe(1);
  expect(changedWords(cjk.left)).toEqual(["界"]);
  expect(changedWords(cjk.right)).toEqual(["道"]);
  expect(cjk.left.map((token) => token.text).join("")).toBe("你好世界");
});

test("diff stays accurate on long transcripts via anchor splitting", () => {
  const base = Array.from({ length: 3000 }, (_, index) => `word${index}`);
  const other = [...base];
  for (let i = 0; i < 29; i += 1) {
    other[i * 100 + 50] = `changed${i}`;
  }
  const diff = diffTranscripts(base.join(" "), other.join(" "));
  expect(diff.wordsLeft).toBe(3000);
  expect(diff.wordsRight).toBe(3000);
  expect(diff.changes).toBe(29);
  expect(changedWords(diff.left)).toHaveLength(29);
  expect(changedWords(diff.right)).toHaveLength(29);
});

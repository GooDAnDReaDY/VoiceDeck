export interface DiffToken {
  text: string;
  changed: boolean;
}

export interface WordDiff {
  left: DiffToken[];
  right: DiffToken[];
  /** Raw changed words: max(deleted, inserted); a replacement counts once. */
  changes: number;
  wordsLeft: number;
  wordsRight: number;
}

interface Piece {
  text: string;
  word: boolean;
}

interface Tokenized {
  pieces: Piece[];
  words: string[];
}

const WORD_RE = /[\p{L}\p{N}\p{M}_]/u;

function isCjk(ch: string): boolean {
  const cp = ch.codePointAt(0) ?? 0;
  return (
    (cp >= 0x2e80 && cp <= 0x9fff) ||
    (cp >= 0xf900 && cp <= 0xfaff) ||
    (cp >= 0x3040 && cp <= 0x30ff) ||
    (cp >= 0xac00 && cp <= 0xd7af)
  );
}

/** Split text into word and separator pieces; CJK characters are words. */
function tokenize(text: string): Tokenized {
  const chars = Array.from(text);
  const pieces: Piece[] = [];
  const words: string[] = [];
  let i = 0;
  const isWord = (ch: string) => WORD_RE.test(ch);
  while (i < chars.length) {
    const ch = chars[i];
    if (isCjk(ch)) {
      pieces.push({ text: ch, word: true });
      words.push(ch.normalize("NFC"));
      i += 1;
    } else if (isWord(ch)) {
      let word = ch;
      i += 1;
      while (i < chars.length) {
        const next = chars[i];
        if (isWord(next)) {
          word += next;
          i += 1;
        } else if (
          (next === "'" || next === "’" || next === "-") &&
          i + 1 < chars.length &&
          isWord(chars[i + 1])
        ) {
          word += next;
          i += 1;
        } else {
          break;
        }
      }
      pieces.push({ text: word, word: true });
      words.push(word.normalize("NFC"));
    } else {
      let sep = ch;
      i += 1;
      while (i < chars.length && !isCjk(chars[i]) && !isWord(chars[i])) {
        sep += chars[i];
        i += 1;
      }
      pieces.push({ text: sep, word: false });
    }
  }
  return { pieces, words };
}

function renderPieces(pieces: Piece[], changed: Uint8Array): DiffToken[] {
  let wordIndex = 0;
  return pieces.map((piece) => {
    if (!piece.word) return { text: piece.text, changed: false };
    const flag = changed[wordIndex] === 1;
    wordIndex += 1;
    return { text: piece.text, changed: flag };
  });
}

interface Marks {
  left: Uint8Array;
  right: Uint8Array;
}

const DP_CELL_LIMIT = 2_000_000;
const MAX_RECURSION = 24;

function markLcs(
  a: string[],
  b: string[],
  aStart: number,
  aEnd: number,
  bStart: number,
  bEnd: number,
  marks: Marks,
): void {
  const n = aEnd - aStart;
  const m = bEnd - bStart;
  const width = m + 1;
  const table = new Uint32Array((n + 1) * width);
  for (let i = n - 1; i >= 0; i -= 1) {
    for (let j = m - 1; j >= 0; j -= 1) {
      table[i * width + j] =
        a[aStart + i] === b[bStart + j]
          ? table[(i + 1) * width + j + 1] + 1
          : Math.max(table[(i + 1) * width + j], table[i * width + j + 1]);
    }
  }
  let i = 0;
  let j = 0;
  while (i < n && j < m) {
    if (a[aStart + i] === b[bStart + j]) {
      i += 1;
      j += 1;
    } else if (table[(i + 1) * width + j] >= table[i * width + j + 1]) {
      marks.left[aStart + i] = 1;
      i += 1;
    } else {
      marks.right[bStart + j] = 1;
      j += 1;
    }
  }
  while (i < n) {
    marks.left[aStart + i] = 1;
    i += 1;
  }
  while (j < m) {
    marks.right[bStart + j] = 1;
    j += 1;
  }
}

interface Anchor {
  a: number;
  b: number;
}

function lisAnchors(candidates: Anchor[]): Anchor[] {
  if (candidates.length === 0) return [];
  const tails: number[] = [];
  const prev = new Int32Array(candidates.length).fill(-1);
  for (let i = 0; i < candidates.length; i += 1) {
    const value = candidates[i].b;
    let lo = 0;
    let hi = tails.length;
    while (lo < hi) {
      const mid = (lo + hi) >> 1;
      if (candidates[tails[mid]].b < value) lo = mid + 1;
      else hi = mid;
    }
    if (lo > 0) prev[i] = tails[lo - 1];
    tails[lo] = i;
  }
  const result: Anchor[] = [];
  let cur = tails[tails.length - 1];
  while (cur >= 0) {
    result.push(candidates[cur]);
    cur = prev[cur];
  }
  result.reverse();
  return result;
}

function uniqueAnchors(
  a: string[],
  b: string[],
  aStart: number,
  aEnd: number,
  bStart: number,
  bEnd: number,
): Anchor[] {
  const counts = new Map<string, { aCount: number; aIndex: number; bCount: number; bIndex: number }>();
  for (let i = aStart; i < aEnd; i += 1) {
    const entry = counts.get(a[i]) ?? { aCount: 0, aIndex: -1, bCount: 0, bIndex: -1 };
    entry.aCount += 1;
    entry.aIndex = i;
    counts.set(a[i], entry);
  }
  for (let j = bStart; j < bEnd; j += 1) {
    const entry = counts.get(b[j]);
    if (!entry) continue;
    entry.bCount += 1;
    entry.bIndex = j;
  }
  const candidates: Anchor[] = [];
  for (let i = aStart; i < aEnd; i += 1) {
    const entry = counts.get(a[i]);
    if (entry && entry.aCount === 1 && entry.bCount === 1) {
      candidates.push({ a: i, b: entry.bIndex });
    }
  }
  return lisAnchors(candidates);
}

function markRange(
  a: string[],
  b: string[],
  aStart: number,
  aEnd: number,
  bStart: number,
  bEnd: number,
  marks: Marks,
  depth = 0,
): void {
  while (aStart < aEnd && bStart < bEnd && a[aStart] === b[bStart]) {
    aStart += 1;
    bStart += 1;
  }
  while (aStart < aEnd && bStart < bEnd && a[aEnd - 1] === b[bEnd - 1]) {
    aEnd -= 1;
    bEnd -= 1;
  }
  const n = aEnd - aStart;
  const m = bEnd - bStart;
  if (n === 0) {
    for (let j = bStart; j < bEnd; j += 1) marks.right[j] = 1;
    return;
  }
  if (m === 0) {
    for (let i = aStart; i < aEnd; i += 1) marks.left[i] = 1;
    return;
  }
  if (n * m <= DP_CELL_LIMIT) {
    markLcs(a, b, aStart, aEnd, bStart, bEnd, marks);
    return;
  }
  const anchors = depth < MAX_RECURSION ? uniqueAnchors(a, b, aStart, aEnd, bStart, bEnd) : [];
  if (anchors.length === 0) {
    for (let i = aStart; i < aEnd; i += 1) marks.left[i] = 1;
    for (let j = bStart; j < bEnd; j += 1) marks.right[j] = 1;
    return;
  }
  let pa = aStart;
  let pb = bStart;
  for (const anchor of anchors) {
    markRange(a, b, pa, anchor.a, pb, anchor.b, marks, depth + 1);
    pa = anchor.a + 1;
    pb = anchor.b + 1;
  }
  markRange(a, b, pa, aEnd, pb, bEnd, marks, depth + 1);
}

/**
 * Word-level transcript diff. Separators/whitespace are preserved in the
 * rendered pieces but do not count as changes; CJK text is diffed per
 * character. Long similar texts use unique-anchor (patience) splitting.
 */
export function diffTranscripts(leftText: string, rightText: string): WordDiff {
  const left = tokenize(leftText);
  const right = tokenize(rightText);
  const marks: Marks = {
    left: new Uint8Array(left.words.length),
    right: new Uint8Array(right.words.length),
  };
  markRange(left.words, right.words, 0, left.words.length, 0, right.words.length, marks);
  let removed = 0;
  let added = 0;
  for (const flag of marks.left) if (flag) removed += 1;
  for (const flag of marks.right) if (flag) added += 1;
  return {
    left: renderPieces(left.pieces, marks.left),
    right: renderPieces(right.pieces, marks.right),
    changes: Math.max(removed, added),
    wordsLeft: left.words.length,
    wordsRight: right.words.length,
  };
}

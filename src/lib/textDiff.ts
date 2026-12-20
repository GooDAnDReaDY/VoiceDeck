export interface DiffToken {
  text: string;
  changed: boolean;
}

export interface WordDiff {
  left: DiffToken[];
  right: DiffToken[];
  changes: number;
  wordsLeft: number;
  wordsRight: number;
}

function splitTokens(text: string): string[] {
  return text.match(/\S+\s*/g) ?? [];
}

/**
 * Word-level LCS diff for comparing two transcripts. Very long texts fall
 * back to a prefix/suffix trim instead of allocating an O(n*m) table.
 */
export function diffTranscripts(leftText: string, rightText: string): WordDiff {
  const left = splitTokens(leftText);
  const right = splitTokens(rightText);
  const wordsLeft = left.filter((token) => token.trim()).length;
  const wordsRight = right.filter((token) => token.trim()).length;
  const result: WordDiff = {
    left: [],
    right: [],
    changes: 0,
    wordsLeft,
    wordsRight,
  };
  let prefix = 0;
  while (prefix < left.length && prefix < right.length && left[prefix] === right[prefix]) {
    result.left.push({ text: left[prefix], changed: false });
    result.right.push({ text: right[prefix], changed: false });
    prefix += 1;
  }
  let leftEnd = left.length;
  let rightEnd = right.length;
  while (leftEnd > prefix && rightEnd > prefix && left[leftEnd - 1] === right[rightEnd - 1]) {
    leftEnd -= 1;
    rightEnd -= 1;
  }
  const suffixLeft = left.slice(leftEnd);
  const suffixRight = right.slice(rightEnd);
  const a = left.slice(prefix, leftEnd);
  const b = right.slice(prefix, rightEnd);
  const applyFallback = () => {
    for (const token of a) {
      result.left.push({ text: token, changed: true });
      result.changes += token.trim() ? 1 : 0;
    }
    for (const token of b) {
      result.right.push({ text: token, changed: true });
      result.changes += token.trim() ? 1 : 0;
    }
  };
  if (a.length * b.length > 4_000_000) {
    applyFallback();
  } else if (a.length > 0 || b.length > 0) {
    const n = a.length;
    const m = b.length;
    const width = m + 1;
    const table = new Uint32Array((n + 1) * width);
    for (let i = n - 1; i >= 0; i -= 1) {
      for (let j = m - 1; j >= 0; j -= 1) {
        table[i * width + j] =
          a[i] === b[j]
            ? table[(i + 1) * width + j + 1] + 1
            : Math.max(table[(i + 1) * width + j], table[i * width + j + 1]);
      }
    }
    let i = 0;
    let j = 0;
    while (i < n && j < m) {
      if (a[i] === b[j]) {
        result.left.push({ text: a[i], changed: false });
        result.right.push({ text: b[j], changed: false });
        i += 1;
        j += 1;
      } else if (table[(i + 1) * width + j] >= table[i * width + j + 1]) {
        result.left.push({ text: a[i], changed: true });
        if (a[i].trim()) result.changes += 1;
        i += 1;
      } else {
        result.right.push({ text: b[j], changed: true });
        if (b[j].trim()) result.changes += 1;
        j += 1;
      }
    }
    while (i < n) {
      result.left.push({ text: a[i], changed: true });
      if (a[i].trim()) result.changes += 1;
      i += 1;
    }
    while (j < m) {
      result.right.push({ text: b[j], changed: true });
      if (b[j].trim()) result.changes += 1;
      j += 1;
    }
  }
  for (const token of suffixLeft) {
    result.left.push({ text: token, changed: false });
  }
  for (const token of suffixRight) {
    result.right.push({ text: token, changed: false });
  }
  return result;
}

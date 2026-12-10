import { useMemo, useState } from "react";
import { useTranslation } from "react-i18next";

function segments(text: string): string[] {
  if (!text) return [];
  // Keep the original punctuation and whitespace: sentence-level alignment
  // must not rewrite the user's text.
  try {
    const AnyIntl = Intl as unknown as {
      Segmenter?: new (
        locale?: string,
        options?: { granularity: string },
      ) => { segment(input: string): Iterable<{ segment: string }> };
    };
    if (!AnyIntl.Segmenter) throw new Error("no Segmenter");
    const segmenter = new AnyIntl.Segmenter(undefined, { granularity: "sentence" });
    return Array.from(segmenter.segment(text), (part) => part.segment);
  } catch {
    const out = text.match(/[^.!?…\n]+[.!?…]*\s*|\n+/g) ?? [];
    return out.length > 0 ? out : [text];
  }
}

function mapped(index: number, fromCount: number, toCount: number): number {
  if (fromCount <= 0 || toCount <= 0) return -1;
  if (fromCount === toCount) return Math.min(index, toCount - 1);
  return Math.min(toCount - 1, Math.floor((index * toCount) / fromCount));
}

/**
 * Source/translation panes with sentence-level hover sync. Word-level
 * cross-language alignment needs a dedicated aligner; sentence/segment
 * highlighting is deterministic for every language pair.
 */
export function BilingualText({
  source,
  translation,
  compact = false,
}: {
  source: string;
  translation: string;
  compact?: boolean;
}) {
  const { t } = useTranslation();
  const sourceParts = useMemo(() => segments(source), [source]);
  const targetParts = useMemo(() => segments(translation), [translation]);
  const [hover, setHover] = useState<{ side: "source" | "target"; index: number } | null>(null);

  const sourceHighlight =
    hover == null
      ? -1
      : hover.side === "source"
        ? hover.index
        : mapped(hover.index, targetParts.length, sourceParts.length);
  const targetHighlight =
    hover == null
      ? -1
      : hover.side === "target"
        ? hover.index
        : mapped(hover.index, sourceParts.length, targetParts.length);

  return (
    <div className={compact ? "bilingual-grid bilingual-compact" : "bilingual-grid"}>
      <div className="bilingual-pane">
        <div className="bilingual-label">{t("translation.source")}</div>
        <div className="bilingual-text">
          {sourceParts.map((part, index) => (
            <span
              key={`s-${index}`}
              className={index === sourceHighlight ? "bilingual-hl" : undefined}
              onMouseEnter={() => setHover({ side: "source", index })}
            >
              {part}
            </span>
          ))}
        </div>
      </div>
      <div className="bilingual-pane">
        <div className="bilingual-label">{t("translation.result")}</div>
        <div className="bilingual-text">
          {targetParts.map((part, index) => (
            <span
              key={`t-${index}`}
              className={index === targetHighlight ? "bilingual-hl" : undefined}
              onMouseEnter={() => setHover({ side: "target", index })}
            >
              {part}
            </span>
          ))}
        </div>
      </div>
    </div>
  );
}

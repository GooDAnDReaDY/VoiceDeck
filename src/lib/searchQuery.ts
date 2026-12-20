/** Convert user-facing local from:/to: dates into UTC epoch bounds. */
export function localizeDateFilters(query: string): string {
  return query.replace(
    /\b(from|to):(\d{4})-(\d{2})-(\d{2})\b/gi,
    (whole, kind: string, ys: string, ms: string, ds: string) => {
      const y = Number(ys);
      const m = Number(ms);
      const d = Number(ds);
      const isEnd = kind.toLowerCase() === "to";
      const date = new Date(
        y,
        m - 1,
        d,
        isEnd ? 23 : 0,
        isEnd ? 59 : 0,
        isEnd ? 59 : 0,
        isEnd ? 999 : 0,
      );
      if (
        Number.isNaN(date.getTime()) ||
        date.getFullYear() !== y ||
        date.getMonth() !== m - 1 ||
        date.getDate() !== d
      ) {
        return whole;
      }
      return `${kind.toLowerCase()}ts:${Math.floor(date.getTime() / 1000)}`;
    },
  );
}

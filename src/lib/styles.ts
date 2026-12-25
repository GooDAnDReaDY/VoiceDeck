// Styles the AI layer can apply to a dictation. The order here is the order in
// the menus: people first (most dictation ends up in a message or a letter),
// then everyday work, then development. `clean` is not offered: it is the
// default behaviour and a chain step ("clean,letter"), not a style a user picks.
export type StyleGroupKey = "people" | "work" | "dev";

export const STYLE_GROUPS: { key: StyleGroupKey; ids: string[] }[] = [
  {
    key: "people",
    ids: ["note", "short", "letter", "sales", "chat", "post", "casual", "business"],
  },
  {
    key: "work",
    ids: ["checklist", "guide", "task", "technical"],
  },
  {
    key: "dev",
    ids: ["spec", "dev", "code", "bugreport"],
  },
];

/** Styles offered in menus, in menu order. */
export const SELECTABLE_STYLES = STYLE_GROUPS.flatMap((group) => group.ids);

/** Every value a style setting may hold, including the hidden chain-only ones. */
export const BUILTIN_STYLES = ["clean", "email", ...SELECTABLE_STYLES];

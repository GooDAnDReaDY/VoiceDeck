import { useTranslation } from "react-i18next";

import { SELECTABLE_STYLES, STYLE_GROUPS } from "../lib/styles";

type PromptOption = { id: string; name: string };

type Props = {
  /** The user's own prompts; they come first so they are never buried. */
  prompts?: PromptOption[];
  /** A legacy value ("clean") that must stay visible, or the select goes blank. */
  current?: string;
};

/**
 * Options for a style select: the user's prompts, then the built-in styles
 * grouped by where the result is going. Rendered inside the parent `select`.
 */
export function StyleOptions({ prompts = [], current }: Props) {
  const { t } = useTranslation();
  const legacy =
    current && !SELECTABLE_STYLES.includes(current) && current !== "email"
      ? current
      : undefined;
  return (
    <>
      {prompts.length > 0 && (
        <optgroup label={t("general.style_group_custom")}>
          {prompts.map((prompt) => (
            <option key={prompt.id} value={prompt.id}>
              {prompt.name}
            </option>
          ))}
        </optgroup>
      )}
      {legacy && (
        <option value={legacy}>
          {legacy === "clean"
            ? t("general.style_none")
            : t(`general.style_${legacy}`, { defaultValue: legacy })}
        </option>
      )}
      {STYLE_GROUPS.map((group) => (
        <optgroup
          key={group.key}
          label={t(`general.style_group_${group.key}`)}
        >
          {group.ids.map((id) => (
            <option key={id} value={id}>
              {t(`general.style_${id}`)}
            </option>
          ))}
        </optgroup>
      ))}
    </>
  );
}

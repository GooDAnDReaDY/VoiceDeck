/** Island scale values and their multiplier; mirrors settings::island_scale_factor (#401). */
export function islandScaleFactor(scale: string | null | undefined): number {
  if (scale === "compact") return 0.8;
  if (scale === "large") return 1.5;
  return 1;
}

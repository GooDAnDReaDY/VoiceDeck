import { test, expect } from "@playwright/test";
import { installTauriMock } from "./mock";

const root = "http://127.0.0.1:4173/";

test("a view that fails to render shows a recoverable card and leaves the rest working", async ({
  page,
}) => {
  // A shape the backend never produces: the Overview activity card cannot
  // render it. Before the boundary this blanked the whole window (#448).
  await installTauriMock(page, "studio", { get_history_stats: { daily: {} } });
  await page.goto(root);
  const card = page.getByTestId("error-boundary");
  await expect(card.getByText("This view failed to render")).toBeVisible();

  // The navigation is outside the broken view and still works.
  await page.getByRole("button", { name: "Input & Output" }).click();
  await expect(page.getByTestId("error-boundary")).toHaveCount(0);
  await expect(page.getByText(/Hold Space/i)).toBeVisible();

  // Back on the broken tab the card returns, and it is not escaped by a
  // retry: a second failure is caught the same way.
  await page.getByRole("button", { name: "Overview & Deck" }).click();
  await expect(card.getByText("This view failed to render")).toBeVisible();
  await card.getByRole("button", { name: "Try again" }).click();
  await expect(card.getByText("This view failed to render")).toBeVisible();
});

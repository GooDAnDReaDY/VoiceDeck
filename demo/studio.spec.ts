import { test, expect } from "@playwright/test";

for (const [width, height, lang] of [
  [1366, 910, "en"],
  [390, 844, "ru"],
  [768, 960, "en"],
  [320, 680, "ru"],
] as const) {
  test(`Studio at ${width}px`, async ({ page }) => {
    const errors: string[] = [];
    page.on("pageerror", (error) => errors.push(error.message));
    await page.setViewportSize({ width, height });
    await page.goto("./?lang=" + lang);
    const screen = page.locator(".screen");
    await expect(screen.locator(".vd-nav-btn")).toHaveCount(10);
    await expect(screen.locator(".grid").first()).toHaveCSS("display", "grid");
    await expect(screen.locator(".studio-content .vd-card-hero")).toBeVisible();
    expect(
      await page.evaluate(() => document.documentElement.scrollWidth),
    ).toBe(width);
    const main = screen.locator(".studio-content");
    expect(
      await main.evaluate((el) => el.scrollWidth - el.clientWidth),
    ).toBeLessThan(2);
    await page.locator(".transport button").last().click();
    await expect(page.locator(".expanded")).toBeVisible();
    await page.keyboard.press("Escape");
    await expect(page.locator(".expanded")).toHaveCount(0);
    await page.locator(".shortcuts button").nth(1).click();
    await expect(screen.locator(".vd-nav-btn.active")).toHaveText(
      lang === "ru" ? /модели/i : /STT Models/i,
    );
    await page.locator(".shortcuts button").nth(2).click();
    await expect(screen.locator(".vd-nav-btn.active")).toHaveText(
      lang === "ru" ? /словарь и правила/i : /Dictionary & Rules/i,
    );
    expect(errors).toEqual([]);
  });
}

test("Sample dictation and file update Studio without microphone access", async ({
  page,
}) => {
  await page.goto("./?lang=en");
  const play = page.getByRole("button", { name: "Try dictation" });
  await expect(page.getByText(/Let's move our meeting/)).toBeVisible();
  await play.click();
  await page.getByRole("button", { name: "Pause", exact: true }).click();
  await page.getByRole("button", { name: "Resume", exact: true }).click();
  const result =
    "Please send the new prototype to the team before our call tomorrow.";
  await expect(page.getByText(result, { exact: true })).toBeVisible({
    timeout: 9000,
  });
  await expect(play).toBeVisible();
  await page.getByRole("button", { name: "View history" }).click();
  await expect(page.locator(".studio-content")).toContainText(result);
  await page.locator(".vd-nav-btn").first().click();
  await page.getByRole("button", { name: "Use sample file" }).click();
  await expect(page.locator(".studio-content")).toContainText(
    "send feedback by Friday.",
    { timeout: 8500 },
  );
});

test("Keyboard shortcuts, cancellation, installation and theme", async ({
  page,
}) => {
  await page.goto("./?lang=en");
  await expect(page.getByText(/Let's move our meeting/)).toBeVisible();
  await page.keyboard.press("Control+Space");
  await expect(page.getByText("Please", { exact: true })).toBeVisible();
  await page.keyboard.press("Escape");
  await expect(page.getByText(/Let's move our meeting/)).toBeVisible();
  await page.getByRole("button", { name: "Light", exact: true }).click();
  await expect(page.locator("html")).toHaveAttribute("data-theme", "light");
  await page.getByRole("button", { name: "Linux", exact: true }).click();
  await expect(page.locator(".command")).toContainText("/VoiceDeck/install.sh");
  await page.getByRole("button", { name: "Windows", exact: true }).click();
  await expect(page.locator(".command")).toContainText(
    "main/scripts/install.ps1",
  );
});

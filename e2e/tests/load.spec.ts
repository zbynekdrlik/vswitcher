import { expect, test } from '../vswitcher.ts';
import type { Page } from '@playwright/test';

const loading = (page: Page) => page.getByText('Načítavam vswitcher…');
const failed = (page: Page) => page.getByText('Stránka sa nenačítala.');

for (const [what, files] of [
  ['the program', '**/*.wasm'],
  ['its frame', '**/vs-ui-*.js'],
  ['the loader', '**/wstack-load.js'],
] as const) {
  test(`without ${what} the page says that it did not load, and can be tried again`, async ({ context, vswitcher, press }) => {
    const page = await context.newPage();
    await page.route(files, (route) => route.fulfill({ status: 404 }));
    await page.goto(vswitcher.address);
    await expect(failed(page)).toBeVisible();
    await expect(loading(page)).toBeHidden();
    await page.unroute(files);
    const again = page.getByRole('button', { name: 'Skúsiť znova' });
    // A button as wide as its words, and not from edge to edge.
    expect((await again.boundingBox())?.width).toBeLessThan(200);
    await press(again);
    await expect(page.locator('#version')).toHaveText(/^v\d/);
    await expect(failed(page)).toHaveCount(0);
  });
}

test('a page whose program comes and cannot start says so', async ({ context, vswitcher }) => {
  const page = await context.newPage();
  await page.addInitScript(() => {
    Reflect.set(WebAssembly, 'instantiate', () => Promise.reject(new RangeError('Out of memory')));
  });
  await page.goto(vswitcher.address);
  await expect(failed(page)).toBeVisible();
  await expect(loading(page)).toBeHidden();
});

test('when the page is there, nothing is left of what stood in its place', async ({ page }) => {
  await expect(loading(page)).toHaveCount(0);
  await expect(failed(page)).toHaveCount(0);
  // An empty place would push the page down.
  const top = await page.locator('header').boundingBox();
  expect(top?.y).toBe(0);
});

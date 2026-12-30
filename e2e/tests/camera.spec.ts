import type { Locator, Page } from '@playwright/test';

import { expect, test } from '../vswitcher.ts';

const buttons = (page: Page) => page.getByRole('navigation', { name: 'Kamery' }).getByRole('link');
const button = (page: Page, name: string) => page.getByRole('link', { name, exact: true });
const large = (page: Page, name: string) => page.getByRole('region', { name, exact: true });

/** How many colours are drawn in it. */
const colours = (picture: Locator) =>
  picture.locator('canvas').evaluate((canvas: HTMLCanvasElement) => {
    const copy = new OffscreenCanvas(64, 36).getContext('2d')!;
    copy.drawImage(canvas, 0, 0, 64, 36);
    return new Set(new Uint32Array(copy.getImageData(0, 0, 64, 36).data.buffer)).size;
  });

test('a camera is chosen, and the choice stays when the page is loaded again', async ({ page, press, vswitcher }) => {
  await press(page.getByRole('link', { name: 'Kamera', exact: true }));
  await expect(large(page, 'Cam 1')).toBeVisible();
  await expect(buttons(page)).toHaveText(['Cam 1', 'Cam 2', 'Cam 3', 'Cam 4', 'Cam 5', 'Cam 6', 'Cam 7']);
  await press(button(page, 'Cam 4'));
  await expect(large(page, 'Cam 4')).toBeVisible();
  await expect(button(page, 'Cam 4')).toHaveAttribute('aria-current', 'true');
  await expect(large(page, 'Cam 1')).toHaveCount(0);
  await expect(page).toHaveURL(/#kamera\/cam4$/);
  await page.reload();
  await expect(large(page, 'Cam 4')).toBeVisible();
  // Also after another screen, and from an address without a camera.
  await press(page.getByRole('link', { name: 'Stav', exact: true }));
  await expect(large(page, 'Cam 4')).toHaveCount(0);
  await press(page.getByRole('link', { name: 'Kamera', exact: true }));
  await expect(large(page, 'Cam 4')).toBeVisible();
  await page.goto(`${vswitcher.address}/#kamera/cam6`);
  await expect(large(page, 'Cam 6')).toBeVisible();
});

test('a window keeps its camera when another one chooses a different one', async ({ page, context, press, vswitcher }) => {
  await press(page.getByRole('link', { name: 'Kamera', exact: true }));
  await expect(large(page, 'Cam 1')).toBeVisible();
  // The address says it now, without a step for the button that goes back.
  await expect(page).toHaveURL(/#kamera\/cam1$/);
  const other = await context.newPage();
  await other.goto(`${vswitcher.address}/#kamera/cam5`);
  await expect(large(other, 'Cam 5')).toBeVisible();
  await page.reload();
  await expect(large(page, 'Cam 1')).toBeVisible();
  // The button of the screen that is open changes nothing.
  await press(page.getByRole('link', { name: 'Kamera', exact: true }));
  await expect(page).toHaveURL(/#kamera\/cam1$/);
  await expect(large(page, 'Cam 1')).toBeVisible();
  await press(page.getByRole('link', { name: 'Stav', exact: true }));
  await expect(page.locator('.large')).toHaveCount(0);
  await expect(page).toHaveURL(/#stav$/);
});

test('nothing on this screen cuts, and its frame says what is on air', async ({ page, press, vswitcher }) => {
  await page.goto(`${vswitcher.address}/#kamera/cam4`);
  const camera = large(page, 'Cam 4');
  await expect(camera).toBeVisible();
  const { program, preview } = await vswitcher.state();
  await press(camera);
  await camera.dblclick();
  await press(button(page, 'Cam 5'));
  await press(button(page, 'Cam 4'));
  const after = await vswitcher.state();
  expect([after.program, after.preview]).toEqual([program, preview]);

  await expect(camera).not.toHaveAttribute('aria-description');
  await vswitcher.command('preview', { source: 'cam4' });
  await expect(camera).toHaveAttribute('aria-description', 'v náhľade');
  await expect(camera).toHaveClass(/preview/);
  await vswitcher.command('take', { kind: 'cut' });
  await expect(camera).toHaveAttribute('aria-description', 'v programe');
  await expect(camera).toHaveClass(/program/);
  await expect(button(page, 'Cam 4')).toHaveClass(/program/);
});

test('a camera that gives nothing is named', async ({ page, vswitcher }) => {
  await vswitcher.signal('cam4', 'lost');
  await page.goto(`${vswitcher.address}/#kamera/cam4`);
  await expect(large(page, 'Cam 4').getByRole('note')).toHaveText('Cam 4 nedáva obraz.');
  await expect(buttons(page).filter({ hasText: 'Cam 4' })).toContainText('bez obrazu');
  await vswitcher.signal('cam4', 'ok');
  await expect(large(page, 'Cam 4').getByRole('note')).toHaveText('Živý obraz je teraz vypnutý.');
});

test('the picture is as large as the window allows, and nothing scrolls', async ({ page, vswitcher }) => {
  await page.goto(`${vswitcher.address}/#kamera/cam4`);
  const camera = large(page, 'Cam 4');
  for (const [width, height] of [[1920, 1010], [1024, 768], [844, 390], [768, 1024], [390, 844], [360, 640]] as const) {
    await page.setViewportSize({ width, height });
    const size = `${width}x${height}`;
    await expect(camera, size).toBeInViewport({ ratio: 1 });
    for (const link of await page.getByRole('link').all()) await expect(link, size).toBeInViewport({ ratio: 1 });
    await expect(page.locator('#version'), size).toBeInViewport({ ratio: 1 });
    const box = (await camera.boundingBox())!;
    expect(box.width / box.height, size).toBeCloseTo(16 / 9, 1);
    // One of its sides has all that is left.
    const buttonsEnd = (await page.getByRole('navigation', { name: 'Kamery' }).boundingBox())!;
    const free = height - (buttonsEnd.y + buttonsEnd.height);
    expect(Math.max(box.width / (width - 24), box.height / (free - 12)), size).toBeGreaterThan(0.98);
    const { scrolls, wide } = await page.evaluate(() => {
      const { scrollHeight, clientHeight, scrollWidth, clientWidth } = document.documentElement;
      return { scrolls: scrollHeight > clientHeight, wide: scrollWidth > clientWidth };
    });
    expect({ scrolls, wide }, size).toEqual({ scrolls: false, wide: false });
  }
});

test.describe('with live pictures', () => {
  test.use({ givesPicture: true });

  test('the camera is seen, and the card works only for the one that is shown', async ({ page, press, vswitcher }) => {
    const [cam4, cam5] = [await vswitcher.card('camera-cam4'), await vswitcher.card('camera-cam5')];
    await page.goto(`${vswitcher.address}/#kamera/cam4`);
    const picture = large(page, 'Cam 4');
    await expect(picture).toHaveClass(/live/, { timeout: 15_000 });
    await expect(picture.getByRole('note')).toHaveCount(0);
    expect(await colours(picture)).toBeGreaterThan(8);
    expect(cam5.takers).toBe(0);

    await press(button(page, 'Cam 5'));
    await expect(large(page, 'Cam 5')).toHaveClass(/live/, { timeout: 15_000 });
    await expect.poll(() => cam4.takers).toBe(0);
    expect(cam5.takers).toBeGreaterThan(0);

    await press(page.getByRole('link', { name: 'Stav', exact: true }));
    await expect.poll(() => cam5.takers).toBe(0);
    cam4.close();
    cam5.close();
  });

  test('the screen of the computer stays on for whoever only watches', async ({ page, vswitcher }) => {
    // Whether a computer without a screen gives the lock is its own thing. What counts is that the page asks, and lets go.
    await page.evaluate(() => {
      const held = { screens: 0 };
      const request = async (what: string) => {
        held.screens += Number(what === 'screen');
        const lock = { released: false, release: async () => void ((lock.released = true), (held.screens -= 1)) };
        return lock;
      };
      Object.defineProperty(navigator, 'wakeLock', { value: { request } });
      Object.assign(window, { held });
    });
    const held = () => page.evaluate(() => (window as unknown as { held: { screens: number } }).held.screens);
    const card = await vswitcher.card('camera-cam4');
    await page.goto(`${vswitcher.address}/#kamera/cam4`);
    await expect(large(page, 'Cam 4')).toHaveClass(/live/, { timeout: 15_000 });
    await expect.poll(held).toBe(1);
    await page.getByRole('link', { name: 'Stav', exact: true }).click();
    await expect.poll(held).toBe(0);
    card.close();
  });

  test('the last picture of a camera that is gone does not stand for a live one', async ({ page, vswitcher }) => {
    // A camera that is recorded goes on giving its last picture.
    const card = await vswitcher.card('camera-cam4');
    await page.goto(`${vswitcher.address}/#kamera/cam4`);
    const picture = large(page, 'Cam 4');
    await expect(picture).toHaveClass(/live/, { timeout: 15_000 });
    await vswitcher.signal('cam4', 'lost');
    await expect(picture.getByRole('note')).toHaveText('Cam 4 nedáva obraz.');
    await expect(picture).not.toHaveClass(/live/);
    await expect(picture.locator('canvas')).toBeHidden();
    await vswitcher.signal('cam4', 'ok');
    await expect(picture).toHaveClass(/live/);
    await expect(picture.getByRole('note')).toHaveCount(0);
    card.close();
  });

  test('two browsers look at different cameras', async ({ page, context, vswitcher }) => {
    const cards = [await vswitcher.card('camera-cam1'), await vswitcher.card('camera-cam4')];
    const other = await context.newPage();
    await page.goto(`${vswitcher.address}/#kamera/cam1`);
    await other.goto(`${vswitcher.address}/#kamera/cam4`);
    await expect(large(page, 'Cam 1')).toHaveClass(/live/, { timeout: 15_000 });
    await expect(large(other, 'Cam 4')).toHaveClass(/live/, { timeout: 15_000 });
    await expect(large(page, 'Cam 1')).toHaveClass(/live/);
    for (const card of cards) card.close();
  });
});

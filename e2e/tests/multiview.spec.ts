import type { Locator, Page } from '@playwright/test';

import { expect, test } from '../vswitcher.ts';

// Two presses that belong together are at most 300 ms apart (vs-hand).
const APART = 600;

test('a press on a field of the multiview is preview, and two quick ones are program', async ({ page, press, vswitcher }) => {
  const multiview = page.getByRole('region', { name: 'Multiview' });
  const field = (name: string) => multiview.getByRole('button', { name: `Obraz ${name}`, exact: true });
  await expect(field('Cam 1')).toHaveAccessibleDescription('v programe');

  await press(field('Cam 5'));
  await expect(field('Cam 5')).toHaveAccessibleDescription('v náhľade');
  expect(await vswitcher.state()).toMatchObject({ program: 'cam1', preview: 'cam5' });

  // Slowly, so it stays a preview.
  await page.waitForTimeout(APART);
  await press(field('Cam 5'));
  await page.waitForTimeout(APART);
  expect(await vswitcher.state()).toMatchObject({ program: 'cam1', preview: 'cam5' });

  await field('Cam 6').dblclick();
  await expect(field('Cam 6')).toHaveAccessibleDescription('v programe');
  expect(await vswitcher.state()).toMatchObject({ program: 'cam6' });
});

test('two quick presses on different fields cut nothing', async ({ page, press, vswitcher }) => {
  const multiview = page.getByRole('region', { name: 'Multiview' });
  await press(multiview.getByRole('button', { name: 'Obraz Cam 3', exact: true }));
  await press(multiview.getByRole('button', { name: 'Obraz Cam 4', exact: true }));
  await expect.poll(async () => (await vswitcher.state()).preview).toBe('cam4');
  expect((await vswitcher.state()).program).toBe('cam1');
});

test('a key that is held down is one press', async ({ page, vswitcher }) => {
  const field = page.getByRole('region', { name: 'Multiview' }).getByRole('button', { name: 'Obraz Cam 5', exact: true });
  const hold = async () => {
    for (let n = 0; n < 6; n++) {
      await page.keyboard.down('Enter');
      await page.waitForTimeout(33);
    }
    await page.keyboard.up('Enter');
    await page.waitForTimeout(APART);
  };
  await field.focus();
  await hold();
  expect(await vswitcher.state()).toMatchObject({ program: 'cam1', preview: 'cam5' });
  // It cuts once, and not there and back again.
  await page.getByRole('button', { name: 'Strih', exact: true }).focus();
  await hold();
  expect(await vswitcher.state()).toMatchObject({ program: 'cam5', preview: 'cam1' });
});

type Happens = { down: number; button?: number } | { click: number } | { key: number };

/// What the browser says of presses, each so many milliseconds ago. Real ones are as far apart as the computer is busy.
const happen = (field: Locator, events: Happens[]) =>
  field.evaluate((field, events) => {
    // Later than it is: the time counts from when the page was opened, and that may have been just now.
    const now = performance.now() + 60_000;
    const send = (event: Event, ago: number) =>
      field.dispatchEvent(Object.defineProperty(event, 'timeStamp', { value: now - ago }));
    for (const event of events) {
      if ('down' in event) {
        const { down, button = 0 } = event;
        send(new PointerEvent('pointerdown', { bubbles: true, isPrimary: true, button }), down);
      } else if ('click' in event) {
        send(new MouseEvent('click', { bubbles: true, detail: 1 }), event.click);
      } else {
        // A key counts no presses.
        send(new MouseEvent('click', { bubbles: true, detail: 0 }), event.key);
      }
    }
  }, events);

const cam5 = (page: Page) =>
  page.getByRole('region', { name: 'Multiview' }).getByRole('button', { name: 'Obraz Cam 5', exact: true });

// On an iPhone the click has the time when the page got to it. When the finger was there, only `pointerdown` says.
test('presses that waited for a busy page are as far apart as the fingers were', async ({ page, vswitcher }) => {
  await happen(cam5(page), [{ down: 800 }, { click: 0 }, { down: 0 }, { click: 0 }]);
  await expect.poll(async () => (await vswitcher.state()).preview).toBe('cam5');
  await page.waitForTimeout(APART);
  expect((await vswitcher.state()).program).toBe('cam1');
  await happen(cam5(page), [{ down: 200 }, { click: 0 }, { down: 0 }, { click: 0 }]);
  await expect.poll(async () => (await vswitcher.state()).program).toBe('cam5');
});

test('a key has its own time, also after a press that made no click', async ({ page, vswitcher }) => {
  // The finger slid off the field, and much later comes one Enter.
  await happen(cam5(page), [{ down: 3000 }, { click: 3000 }, { down: 2900 }, { key: 0 }]);
  await expect.poll(async () => (await vswitcher.state()).preview).toBe('cam5');
  await page.waitForTimeout(APART);
  expect((await vswitcher.state()).program).toBe('cam1');
  // The other button clicks nothing, and two quick ones after it are two.
  await happen(cam5(page), [{ down: 2000, button: 2 }, { key: 100 }, { key: 0 }]);
  await expect.poll(async () => (await vswitcher.state()).program).toBe('cam5');
});

test('a double click on a camera for Moderatori does nothing else', async ({ page, vswitcher, press }) => {
  await page.setViewportSize({ width: 1366, height: 768 });
  const row = page.getByRole('button', { name: /^Kamera Moderatori/ });
  const cameras = page.getByRole('group', { name: 'Kamera Moderatori' });
  for (const name of ['Cam 1', 'Cam 2', 'Cam 6']) {
    await press(row);
    const place = (await cameras.getByRole('button', { name, exact: true }).boundingBox())!;
    const at = [place.x + place.width / 2, place.y + place.height / 2] as const;
    await page.mouse.dblclick(...at);
    await expect(row).toContainText(name);
    await expect(cameras).toHaveCount(0);
    expect(await vswitcher.state()).toMatchObject({ program: 'cam1', preview: 'cam2' });
  }
});

test('what the multiview shows changes with its layout, and its fields stay inside it', async ({ page, vswitcher }) => {
  const multiview = page.getByRole('region', { name: 'Multiview' });
  const inside = async () => {
    const whole = await multiview.boundingBox();
    expect(whole).not.toBeNull();
    for (const field of await multiview.locator('> *').all()) {
      const place = await field.boundingBox();
      expect(place!.width).toBeGreaterThan(20);
      expect(place!.x).toBeGreaterThanOrEqual(whole!.x - 1);
      expect(place!.y).toBeGreaterThanOrEqual(whole!.y - 1);
      expect(place!.x + place!.width).toBeLessThanOrEqual(whole!.x + whole!.width + 1);
      expect(place!.y + place!.height).toBeLessThanOrEqual(whole!.y + whole!.height + 1);
    }
    expect(whole!.width / whole!.height).toBeCloseTo(16 / 9, 1);
  };
  await inside();
  const settings = await vswitcher.settings();
  settings.names.find((it: { id: string }) => it.id === 'cam2').name = 'Bubny';
  await vswitcher.setSettings(settings);
  await expect(multiview.getByRole('button', { name: 'Obraz Bubny', exact: true })).toBeVisible();
  await inside();
});

test('a wide screen shows the multiview with the whole bar under it, without scrolling', async ({ page, vswitcher }) => {
  await page.setViewportSize({ width: 1366, height: 768 });
  await isWhole(page, /^(Strih|Prelínačka|CG .*|Kamera Moderatori.*|Nahrávať program.*)$/, 6);
  // The cameras for Moderatori lie over the multiview, and the bar stays where it is.
  const strih = page.getByRole('button', { name: 'Strih', exact: true });
  const before = await strih.boundingBox();
  await page.getByRole('button', { name: /^Kamera Moderatori/ }).click();
  await expect(page.getByRole('group', { name: 'Kamera Moderatori' })).toBeInViewport({ ratio: 1 });
  expect(await strih.boundingBox()).toEqual(before);
  await page.getByRole('group', { name: 'Kamera Moderatori' }).getByRole('button', { name: 'Cam 4', exact: true }).click();
  await expect.poll(async () => (await vswitcher.state()).moderatori.camera).toBe('cam4');
  await vswitcher.signal('cam3', 'lost');
  await vswitcher.signal('cam4', 'lost');
  const alert = page.getByRole('alert').getByText('Cam 3 nemá obraz');
  await expect(alert).toBeInViewport({ ratio: 1 });
  // The first one can be read whole, and that there are others.
  const isCut = await alert.evaluate((alert) => alert.scrollWidth > alert.clientWidth);
  expect(isCut).toBe(false);
  await expect(page.getByRole('alert').getByText('+1', { exact: true })).toBeInViewport({ ratio: 1 });
  const [over, under] = [await alert.boundingBox(), await page.getByRole('region', { name: 'Multiview' }).boundingBox()];
  expect(over!.y + over!.height).toBeLessThanOrEqual(under!.y);
  // The multiview says it itself.
  await expect(page.getByLabel('Program', { exact: true })).toBeHidden();
  await page.setViewportSize({ width: 390, height: 844 });
  await expect(page.getByLabel('Program', { exact: true })).toBeVisible();
});

test('a phone that lies shows the whole multiview and what cuts beside it', async ({ page }) => {
  // What Safari leaves of an iPhone 15, and a larger one.
  for (const [width, height] of [[734, 343], [932, 400]] as const) {
    await page.setViewportSize({ width, height });
    await isWhole(page, /^(Strih|Prelínačka|CG .*)$/, 4);
  }
});

test('a multiview of another shape fits in a wide screen too', async ({ page, vswitcher }) => {
  await page.setViewportSize({ width: 1366, height: 768 });
  const { multiview } = (await vswitcher.state()).views;
  await vswitcher.setView('multiview', { ...multiview, width: 2560, height: 1920 });
  const box = async () => (await page.getByRole('region', { name: 'Multiview' }).boundingBox())!;
  await expect.poll(async () => (await box()).width / (await box()).height).toBeCloseTo(4 / 3, 1);
  await isWhole(page, /^(Strih|Prelínačka)$/, 2);
});

/** The multiview and these buttons are seen without scrolling. */
async function isWhole(page: Page, buttons: RegExp, count: number): Promise<void> {
  await expect(page.getByRole('region', { name: 'Multiview' })).toBeInViewport({ ratio: 1 });
  const all = page.getByRole('button', { name: buttons });
  await expect(all).toHaveCount(count);
  for (const button of await all.all()) await expect(button).toBeInViewport({ ratio: 1 });
}

test('a page that is not on https says where the live picture is', async ({ page }) => {
  // Only the browser's own computer is as good as https, and there the tests run.
  await page.addInitScript(() => Object.defineProperty(window, 'isSecureContext', { value: false }));
  await page.reload();
  const why = page.getByRole('region', { name: 'Multiview' }).getByRole('note');
  await expect(why).toHaveText('Živý obraz ide len na adrese, ktorá sa začína https://.');
});

test.describe('with a live picture', () => {
  test.use({ givesPicture: true });

  test('it is seen in the place of the names, clicks go on, and without it the names are back', async ({ page, press, vswitcher }) => {
    const multiview = page.getByRole('region', { name: 'Multiview' });
    const why = multiview.getByRole('note');
    const cam5 = multiview.getByRole('button', { name: 'Obraz Cam 5', exact: true });
    const colour = () => cam5.evaluate((field) => getComputedStyle(field).color);
    const hidden = 'rgba(0, 0, 0, 0)';
    await expect(why).toHaveText('Živý obraz na strihu nie je spustený.');
    expect(await colour()).not.toBe(hidden);

    const card = await vswitcher.card();
    await expect.poll(colour, { timeout: 15_000 }).toBe(hidden);
    await expect(why).toHaveCount(0);
    // It is as large as the fields over it, and something is drawn in it.
    const canvas = multiview.locator('canvas');
    expect(await canvas.boundingBox()).toEqual(await multiview.boundingBox());
    const drawn = await canvas.evaluate((canvas: HTMLCanvasElement) => {
      const copy = new OffscreenCanvas(64, 36).getContext('2d')!;
      copy.drawImage(canvas, 0, 0, 64, 36);
      return new Set(new Uint32Array(copy.getImageData(0, 0, 64, 36).data.buffer)).size;
    });
    expect(drawn).toBeGreaterThan(8);
    await press(cam5);
    await expect.poll(async () => (await vswitcher.state()).preview).toBe('cam5');

    card.close();
    await expect(why).toHaveText('Živý obraz na strihu nie je spustený.');
    expect(await colour()).not.toBe(hidden);
  });

  test('a picture that does not come is missed after a while', async ({ page, vswitcher }) => {
    const card = await vswitcher.deadCard();
    const why = page.getByRole('region', { name: 'Multiview' }).getByRole('note');
    await expect(why).toHaveText('Na živý obraz sa stále čaká.', { timeout: 15_000 });
    card.close();
  });

  test('the card works only while the control screen is open', async ({ page, press, vswitcher }) => {
    const card = await vswitcher.card();
    await expect.poll(() => card.takers, { timeout: 15_000 }).toBeGreaterThan(0);
    await press(page.getByRole('link', { name: 'Stav', exact: true }));
    await expect.poll(() => card.takers).toBe(0);
    await press(page.getByRole('link', { name: 'Ovládanie' }));
    await expect.poll(() => card.takers, { timeout: 15_000 }).toBeGreaterThan(0);
    card.close();
  });
});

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
  for (const what of [page.getByRole('region', { name: 'Multiview' }), page.getByRole('button', { name: 'Strih', exact: true })]) {
    await expect(what).toBeInViewport({ ratio: 1 });
  }
  await vswitcher.signal('cam3', 'lost');
  await vswitcher.signal('cam4', 'lost');
  const alert = page.getByRole('alert').getByText('Cam 3 nemá obraz');
  await expect(alert).toBeInViewport({ ratio: 1 });
  const [over, under] = [await alert.boundingBox(), await page.getByRole('region', { name: 'Multiview' }).boundingBox()];
  expect(over!.y + over!.height).toBeLessThanOrEqual(under!.y);
  // The multiview says it itself.
  await expect(page.getByLabel('Program', { exact: true })).toBeHidden();
  await page.setViewportSize({ width: 390, height: 844 });
  await expect(page.getByLabel('Program', { exact: true })).toBeVisible();
});

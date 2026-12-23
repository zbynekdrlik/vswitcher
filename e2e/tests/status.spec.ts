import { expect, test } from '../vswitcher.ts';

test('the status says what is wrong', async ({ page, vswitcher, press }) => {
  await press(page.getByRole('link', { name: 'Stav', exact: true }));
  const cameras = page.getByRole('listitem').filter({ hasText: 'Kamery' });
  await expect(cameras).toContainText('všetkých 7');
  await vswitcher.signal('cam6', 'lost');
  await expect(cameras).toContainText('6 zo 7, chýba Cam 6');
  await expect(page.getByRole('listitem').filter({ hasText: 'Program do streamu' })).toContainText('v poriadku');
});

test('an output over NDI is turned on, and a page is loaded again', async ({ page, vswitcher, press }) => {
  await press(page.getByRole('link', { name: 'Stav', exact: true }));
  const output = page.getByRole('switch', { name: '2ME PGM' });
  await expect(output).toHaveAttribute('aria-checked', 'false');
  await press(output);
  await expect(output).toHaveAttribute('aria-checked', 'true');
  await expect(page.getByRole('listitem').filter({ has: output })).toContainText('berie ho 1 zariadenie');
  expect((await vswitcher.state()).ndi.program.on).toBe(true);

  const reloads = async () => {
    const { sources } = await vswitcher.state();
    return sources.find((source: { id: string }) => source.id === 'bible').reloads;
  };
  const before = await reloads();
  await press(page.getByRole('button', { name: 'Bible: načítať znova' }));
  await expect.poll(reloads).toBe(before + 1);
});

test('a screen at the strih shows something else', async ({ page, vswitcher, press }) => {
  await press(page.getByRole('link', { name: 'Stav', exact: true }));
  const screen = page.getByLabel('HDMI-1');
  await expect(screen).toHaveValue('program');
  await screen.selectOption('Multiview');
  await expect.poll(async () => (await vswitcher.state()).outputs['HDMI-1'].show).toBe('multiview');
});

test('a choice always shows what is true', async ({ page, vswitcher, press }) => {
  await press(page.getByRole('link', { name: 'Stav', exact: true }));
  const screen = page.getByLabel('HDMI-1');
  for (const show of ['Multiview', 'Program']) {
    await screen.selectOption(show);
    await expect.poll(async () => (await vswitcher.state()).outputs['HDMI-1'].show).toBe(show.toLowerCase());
  }
  await vswitcher.command('outputs/HDMI-1', { show: 'multiview' });
  await expect(screen).toHaveValue('multiview');
});

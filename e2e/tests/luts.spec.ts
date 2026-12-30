import type { Locator, Page } from '@playwright/test';
import { expect, test, type Vswitcher } from '../vswitcher.ts';

const NEGATIVE = 'TITLE "Negative"\nLUT_1D_SIZE 2\n1 1 1\n0 0 0\n';

type Press = (what: Locator) => Promise<void>;

/** Chooses a file as a person does, in the window that the browser opens. */
async function choose(page: Page, press: Press, name: string, text: string): Promise<void> {
  const opened = page.waitForEvent('filechooser');
  await press(page.getByText('Pridať LUT zo súboru'));
  await (await opened).setFiles({ name, mimeType: '', buffer: Buffer.from(text) });
}

const luts = async (vswitcher: Vswitcher) => (await vswitcher.state()).luts;

test('an own LUT is added from a file, chosen for a field and deleted', async ({ page, vswitcher, press }) => {
  await press(page.getByRole('link', { name: 'Nastavenia' }));
  await press(page.getByText('Vlastné LUT'));
  await choose(page, press, 'Look 709.cube', NEGATIVE);
  const line = page.locator('.luts li');
  await expect(line).toContainText('Look 709');
  await expect(line).toContainText('2 body');
  expect(await luts(vswitcher)).toEqual([{ id: 'lut-1', name: 'Look 709', points: 2 }]);

  await press(page.getByRole('link', { name: /^Rozloženie obrazov/ }));
  await press(page.getByRole('button', { name: 'Obraz pre shading', exact: true }));
  const field = page.locator('.area').nth(2).getByRole('button').nth(1);
  await press(field);
  const types = page.getByRole('group', { name: 'False color' }).getByRole('button');
  await expect(types).toHaveText(['Bez false color', 'RED Video', 'ARRI', 'Spektrum', 'Look 709']);
  await press(types.last());
  await expect(types.last()).toHaveAttribute('aria-pressed', 'true');
  await expect(field).toHaveClass(/false-color/);
  const shown = async () => (await vswitcher.state()).views.shading.areas[2].fields[1].falseColor;
  await expect.poll(shown).toBe('lut:lut-1');

  // What somebody else adds meanwhile can be chosen too.
  await vswitcher.command('luts/other', { name: 'Iná', text: NEGATIVE }, 'PUT');
  await expect(types.last()).toHaveText('Iná');
  await expect(types.nth(4)).toHaveAttribute('aria-pressed', 'true');

  await press(page.getByRole('link', { name: '← Nastavenia' }));
  await press(page.getByText('Vlastné LUT'));
  await press(page.getByRole('button', { name: 'Look 709: Zmazať' }));
  await expect(line).toHaveCount(2);
  await press(page.getByRole('button', { name: 'Look 709: Naozaj zmazať?' }));
  await expect(line).toHaveCount(1);
  await expect(line).toContainText('Iná');
  expect(await shown()).toBe('off');
});

test('a broken LUT says why, and can be chosen again when it is repaired', async ({ page, vswitcher, press }) => {
  await press(page.getByRole('link', { name: 'Nastavenia' }));
  await press(page.getByText('Vlastné LUT'));
  const why = page.locator('.luts').getByRole('alert');
  await choose(page, press, 'look.cube', 'LUT_1D_SIZE 2\n1 1 1\n0 0\n');
  await expect(why).toHaveText('Riadok 3: namiesto troch čísel je tam niečo iné.');
  await choose(page, press, 'holiday.jpg', '\u0000\u0001 not a LUT');
  await expect(why).toHaveText(/^Toto nie je LUT/);
  expect(await luts(vswitcher)).toEqual([]);

  await choose(page, press, 'look.cube', NEGATIVE);
  await expect(page.locator('.luts li')).toContainText('look');
  await expect(why).toHaveText('');
});

test('the biggest LUT gets there, and there is room for sixteen', async ({ page, vswitcher, press }) => {
  for (let n = 2; n <= 16; n += 1) await vswitcher.command(`luts/lut-${n}`, { name: `LUT ${n}`, text: NEGATIVE }, 'PUT');
  await press(page.getByRole('link', { name: 'Nastavenia' }));
  await press(page.getByText('Vlastné LUT'));
  await expect(page.locator('.luts li')).toHaveCount(15);
  const at = (n: number) => ((n % 65) / 64).toFixed(8);
  const rows = Array.from({ length: 65 ** 3 }, (_, n) => `${at(n)} ${at(Math.floor(n / 65))} ${at(Math.floor(n / 65 ** 2))}`);
  await choose(page, press, 'biggest.cube', `LUT_3D_SIZE 65\r\n${rows.join('\r\n')}\r\n`);
  await expect(page.locator('.luts li')).toHaveCount(16, { timeout: 25_000 });
  expect((await luts(vswitcher)).at(-1)).toEqual({ id: 'lut-1', name: 'biggest', points: 65 });
  await expect(page.locator('.luts input')).toBeDisabled();
  await expect(page.getByText('Viac sa ich nezmestí')).toBeVisible();
});

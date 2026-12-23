import { expect, test } from '../vswitcher.ts';

test('settings are written, stored and there after the page is opened again', async ({ page, vswitcher, press }) => {
  await press(page.getByRole('link', { name: 'Nastavenia' }));
  const save = page.getByRole('button', { name: 'Uložiť' });
  await expect(save).toBeDisabled();
  await press(page.getByText('Názvy zdrojov'));
  await page.getByLabel('cam2', { exact: true }).fill('Pódium');
  await press(page.getByText('Stránky a NDI zdroje'));
  await page.getByLabel('Bible: veľkosť v %').fill('150');
  await press(page.getByText('Časy a kvalita'));
  await page.getByLabel('Prelínačka zdrojov (s)').fill('0,8');
  await press(save);
  await expect(page.getByRole('status')).toHaveText('Uložené');
  const state = await vswitcher.state();
  expect(state.fades).toEqual({ sourcesMs: 800, cgMs: 500 });
  expect(state.sources[1].name).toBe('Pódium');
  expect(state.sources.find((source: { id: string }) => source.id === 'bible').zoom).toBe(150);

  await page.reload();
  await press(page.getByText('Časy a kvalita'));
  await expect(page.getByLabel('Prelínačka zdrojov (s)')).toHaveValue('0,8');
  await press(page.getByRole('link', { name: 'Ovládanie' }));
  await expect(page.getByRole('button', { name: 'Pódium' })).toBeVisible();
});

test('what cannot be set is said and stays on the screen', async ({ page, vswitcher, press }) => {
  await press(page.getByRole('link', { name: 'Nastavenia' }));
  await press(page.getByText('Časy a kvalita'));
  const fade = page.getByLabel('Prelínačka zdrojov (s)');
  await fade.fill('dlho');
  await press(page.getByRole('button', { name: 'Uložiť' }));
  await expect(page.getByRole('status')).toHaveText('Prelínačka trvá 0 až 10 sekúnd');
  await expect(fade).toHaveValue('dlho');
  await press(page.getByRole('button', { name: 'Zahodiť zmeny' }));
  await expect(page.getByRole('button', { name: 'Uložiť' })).toBeDisabled();
  await press(page.getByText('Časy a kvalita'));
  await expect(fade).toHaveValue('0,5');
  expect((await vswitcher.state()).fades.sourcesMs).toBe(500);
});

test('an output over NDI is added, named and taken away', async ({ page, vswitcher, press }) => {
  await press(page.getByRole('link', { name: 'Nastavenia' }));
  await press(page.getByText('Výstupy cez NDI'));
  await press(page.getByRole('button', { name: 'Pridať výstup' }));
  await page.getByLabel('Meno v sieti').last().fill('Foyer');
  await page.getByLabel('Výstup 1: čo ukazuje').selectOption('Cam 3');
  await press(page.getByRole('button', { name: 'interkom: zmazať' }));
  await press(page.getByRole('button', { name: 'Uložiť' }));
  await expect(page.getByRole('status')).toHaveText('Uložené');
  const { ndi } = await vswitcher.state();
  expect(Object.keys(ndi).sort()).toEqual(['grading', 'multiview', 'output-1', 'preview', 'program']);
  expect(ndi['output-1']).toMatchObject({ name: 'Foyer', show: 'cam3', on: false });
});

test('a field of a view shows something else, in false colour, and its area is divided', async ({ page, vswitcher, press }) => {
  await press(page.getByRole('link', { name: 'Nastavenia' }));
  await press(page.getByRole('link', { name: /Rozloženie obrazov/ }));
  await press(page.getByRole('button', { name: 'Obraz pre shading' }));
  const area = async (n: number) => (await vswitcher.state()).views.shading.areas[n];
  await press(page.getByRole('button', { name: 'Cam 2', exact: true }).first());
  await page.getByLabel('V poli je').selectOption('Cam 6');
  await expect.poll(async () => (await area(2)).fields[1].source).toBe('cam6');
  await press(page.getByRole('button', { name: 'ARRI' }));
  await expect.poll(async () => (await area(2)).fields[1].falseColor).toBe('arri');
  await press(page.getByRole('button', { name: 'Stĺpce v tejto časti: viac' }));
  await expect.poll(async () => (await area(2)).cols).toBe(3);
  expect((await area(2)).fields).toHaveLength(6);
  await expect(page.locator('.area').nth(2).getByRole('button')).toHaveCount(6);
});

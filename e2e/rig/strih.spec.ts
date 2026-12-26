import { expect, test } from '../vswitcher.ts';

type Source = { id: string; name: string; kind: string; signal: string };

test('the page cuts the real cameras', async ({ page, vswitcher, press }) => {
  const sources: Source[] = (await vswitcher.state()).sources;
  const cameras = sources.filter((one) => one.kind === 'camera' && one.signal === 'ok');
  expect(cameras.length).toBeGreaterThan(1);
  const strih = page.getByRole('button', { name: 'Strih', exact: true });
  for (const camera of cameras) {
    await press(page.getByRole('button', { name: camera.name, exact: true }));
    await expect(page.getByLabel('Náhľad', { exact: true })).toContainText(camera.name);
    await press(strih);
    await expect(page.getByLabel('Program', { exact: true })).toContainText(camera.name);
    await expect.poll(async () => (await vswitcher.state()).tally.program).toEqual([camera.id]);
  }
});

test('the page fades to Moderatori and lays CG over the program', async ({ page, vswitcher, press }) => {
  await press(page.getByRole('button', { name: 'Moderatori', exact: true }));
  await expect(page.getByLabel('Náhľad', { exact: true })).toContainText('Moderatori');
  await press(page.getByRole('button', { name: 'Prelínačka' }));
  await expect(page.getByLabel('Program', { exact: true })).toContainText('Moderatori');
  const presenter = page.getByRole('button', { name: /CG Presenter/ });
  await press(presenter);
  await expect.poll(async () => (await vswitcher.state()).cg.presenter.state).toBe('on');
  await press(presenter);
  await expect.poll(async () => (await vswitcher.state()).cg.presenter.state).toBe('off');
});

test('a scene with a new page over a camera is made, cut and deleted while the program runs', async ({ page, vswitcher, press }) => {
  const state = async () => await vswitcher.state();
  const camera = (await state()).sources.find((one: Source) => one.kind === 'camera' && one.signal === 'ok');
  const add = async (what: string) => {
    await page.getByLabel('Zdroj, ktorý sa pridá').selectOption(what);
    await press(page.getByRole('button', { name: 'Pridať', exact: true }));
  };
  await page.goto(`${vswitcher.address}/#sceny`);
  await press(page.getByRole('button', { name: '+ Nová scéna' }));
  await expect(page.getByLabel('Názov scény')).toHaveValue('Nová scéna');
  await add(`${camera.name} (kamera)`);
  await expect(page.getByRole('switch', { name: camera.name })).toBeVisible();
  await add('Nová stránka…');
  await press(page.getByRole('button', { name: /^Nová stránka stránka/ }));
  // What vswitcher says about itself is a page that every strih has.
  await page.getByLabel('Adresa stránky').fill(`${vswitcher.address}/api/status`);
  await page.getByLabel('Adresa stránky').press('Enter');
  const find = async (name: string): Promise<Source | undefined> =>
    (await state()).sources.find((one: Source) => one.name === name);
  await expect.poll(async () => (await find('Nová stránka'))?.signal, { timeout: 20_000 }).toBe('ok');

  await press(page.getByRole('link', { name: 'Ovládanie' }));
  await press(page.getByRole('button', { name: 'Nová scéna', exact: true }));
  await press(page.getByRole('button', { name: 'Strih', exact: true }));
  await expect(page.getByLabel('Program', { exact: true })).toContainText('Nová scéna');
  await expect.poll(async () => (await state()).tally.program).toContain(camera.id);
  // Twice away from it, so it is in the preview no more.
  for (const name of [camera.name, 'Moderatori']) {
    await press(page.getByRole('button', { name, exact: true }));
    await press(page.getByRole('button', { name: 'Strih', exact: true }));
  }

  await page.goto(`${vswitcher.address}/#sceny`);
  await press(page.getByRole('group', { name: 'Scény' }).getByRole('button', { name: /^Nová scéna/ }));
  await press(page.getByRole('button', { name: 'Zmazať scénu' }));
  await press(page.getByRole('button', { name: 'Naozaj zmazať?' }));
  await expect.poll(async () => await find('Nová scéna')).toBeUndefined();
  await press(page.getByRole('button', { name: 'Všetky zdroje' }));
  await press(page.getByRole('button', { name: 'Nová stránka: Zmazať' }));
  await press(page.getByRole('button', { name: 'Nová stránka: Naozaj zmazať?' }));
  await expect.poll(async () => await find('Nová stránka')).toBeUndefined();
});

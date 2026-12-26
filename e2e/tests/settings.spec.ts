import { expect, pause, slow, test } from '../vswitcher.ts';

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
  await expect(page.getByRole('status')).toHaveText('Zmeny platia');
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

test('an NDI source covers the whole camera when its transparency is off', async ({ page, vswitcher, press }) => {
  await press(page.getByRole('link', { name: 'Nastavenia' }));
  await press(page.getByText('Stránky a NDI zdroje'));
  const turn = page.getByRole('switch', { name: 'SP-program: priehľadnosť' });
  await expect(turn).toHaveAttribute('aria-checked', 'true');
  // A page is made to lie over a camera.
  await expect(page.getByRole('switch', { name: 'Bible: priehľadnosť' })).toHaveCount(0);
  await press(turn);
  await expect(turn).toHaveText('vypnuté');
  const transparent = async () => {
    const { sources } = await vswitcher.state();
    return sources.find((source: { id: string }) => source.id === 'sp-program').transparent;
  };
  // It is written on the screen only.
  expect(await transparent()).toBe(true);
  await press(page.getByRole('button', { name: 'Uložiť' }));
  await expect(page.getByRole('status')).toHaveText('Zmeny platia');
  expect(await transparent()).toBe(false);
  await page.reload();
  await press(page.getByText('Stránky a NDI zdroje'));
  await expect(turn).toHaveAttribute('aria-checked', 'false');
});

test('a camera is made larger', async ({ page, vswitcher, press }) => {
  await press(page.getByRole('link', { name: 'Nastavenia' }));
  await press(page.getByText('Zväčšenie kamier v %'));
  const camera = page.getByLabel('Cam 3', { exact: true });
  await expect(camera).toHaveValue('100');
  await camera.fill('105');
  await press(page.getByRole('button', { name: 'Uložiť' }));
  await expect(page.getByRole('status')).toHaveText('Zmeny platia');
  const { sources } = await vswitcher.state();
  const zoom = (id: string) => sources.find((source: { id: string }) => source.id === id).zoom;
  expect([zoom('cam2'), zoom('cam3')]).toEqual([100, 105]);
});

test('a camera is recorded together with the program', async ({ page, vswitcher, press }) => {
  await press(page.getByRole('link', { name: 'Nastavenia' }));
  await press(page.getByText('Kamery nahrávané s programom'));
  const camera = page.getByRole('switch', { name: 'cam2 s programom' });
  await expect(camera).toHaveAttribute('aria-checked', 'false');
  await press(camera);
  await expect(camera).toHaveAttribute('aria-checked', 'true');
  // It is written on the screen only.
  expect((await vswitcher.settings()).recordWithProgram).toEqual([]);
  await press(page.getByRole('button', { name: 'Uložiť' }));
  await expect(page.getByRole('status')).toHaveText('Zmeny platia');
  await vswitcher.command('recording', { active: true });
  await expect.poll(async () => (await vswitcher.state()).cameraRecordings).toMatchObject({ cam2: { withProgram: true } });
  await vswitcher.command('recording', { active: false });
  await expect.poll(async () => (await vswitcher.state()).cameraRecordings).toEqual({});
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
  await expect(page.getByRole('status')).toHaveText('Zmeny platia');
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

test('after an area is divided the same field is picked', async ({ page, vswitcher, press }) => {
  await page.goto(`${vswitcher.address}/#rozlozenie`);
  await press(page.getByRole('button', { name: 'Obraz pre shading' }));
  const area = page.locator('.area').nth(2);
  await press(area.getByRole('button').nth(3));
  const what = page.getByLabel('V poli je');
  await expect(what).toHaveValue('program');
  await press(page.getByRole('button', { name: 'Stĺpce v tejto časti: viac' }));
  await expect(area.getByRole('button')).toHaveCount(6);
  await expect(what).toHaveValue('program');
  await press(page.getByRole('button', { name: 'Riadky v tejto časti: menej' }));
  await expect(area.getByRole('button')).toHaveCount(3);
  // The field is not there any more.
  await expect(what).toHaveCount(0);
});

test('an output that somebody else has added meanwhile stays', async ({ page, vswitcher, press }) => {
  await press(page.getByRole('link', { name: 'Nastavenia' }));
  await press(page.getByText('Výstupy cez NDI'));
  const name = page.getByLabel('Meno v sieti').first();
  await expect(name).toBeVisible();
  const settings = await vswitcher.settings();
  settings.ndi.push({ id: 'output-1', name: 'Projektor', show: 'program', on: true });
  await vswitcher.setSettings(settings);
  await name.fill('Zmenené');
  await press(page.getByRole('button', { name: 'Uložiť' }));
  await expect(page.getByRole('status')).toHaveText('Zmeny platia');
  const { ndi } = await vswitcher.state();
  expect(ndi['output-1']).toMatchObject({ name: 'Projektor', on: true });
  expect(Object.values(ndi).map((output) => (output as { name: string }).name)).toContain('Zmenené');
});

test('settings that did not come are asked for again', async ({ page, press }) => {
  let isLost = true;
  await page.route('**/api/v1/settings', (route) =>
    isLost ? route.fulfill({ status: 200, body: 'half of an ans' }) : route.continue(),
  );
  await press(page.getByRole('link', { name: 'Nastavenia' }));
  await expect(page.getByText('Čakám na nastavenia')).toBeVisible();
  isLost = false;
  await expect(page.getByText('Názvy zdrojov')).toBeVisible();
});

test('nothing is written into settings that are being saved', async ({ page, press }) => {
  await press(page.getByRole('link', { name: 'Nastavenia' }));
  await press(page.getByText('Názvy zdrojov'));
  await page.getByLabel('cam1', { exact: true }).fill('Prvá');
  await page.route('**/api/v1/settings', async (route) => {
    await new Promise((resolve) => setTimeout(resolve, 600));
    await route.continue();
  });
  await press(page.getByRole('button', { name: 'Uložiť' }));
  await expect(page.getByLabel('cam2', { exact: true })).toBeDisabled();
  await expect(page.getByRole('status')).toHaveText('Zmeny platia');
  await press(page.getByText('Názvy zdrojov'));
  await expect(page.getByLabel('cam2', { exact: true })).toBeEnabled();
});

test('quick changes of a layout on a slow line are all kept', async ({ page, vswitcher, press }) => {
  await page.goto(`${vswitcher.address}/#rozlozenie`);
  await slow(page, () => pause(400));
  await press(page.getByRole('button', { name: 'Obraz pre shading' }));
  await press(page.locator('.area').nth(2).getByRole('button').nth(1));
  await page.getByLabel('V poli je').selectOption('Cam 6');
  await press(page.getByRole('button', { name: 'ARRI' }));
  await press(page.getByRole('button', { name: 'Stĺpce v tejto časti: viac' }));
  await expect.poll(async () => (await vswitcher.state()).views.shading.areas[2]).toMatchObject({
    cols: 3,
    fields: [{ source: 'cam1' }, { source: 'cam6', falseColor: 'arri' }, {}, { source: 'cam3' }, { source: 'program' }, {}],
  });
});

test('what is pressed right after a division is for the same field', async ({ page, vswitcher, press }) => {
  await page.goto(`${vswitcher.address}/#rozlozenie`);
  await slow(page, () => pause(400));
  await press(page.getByRole('button', { name: 'Obraz pre shading' }));
  await press(page.locator('.area').nth(2).getByRole('button').nth(2));
  const what = page.getByLabel('V poli je');
  await expect(what).toHaveValue('cam3');
  const more = page.getByRole('button', { name: 'Stĺpce v tejto časti: viac' });
  await press(more);
  await press(more);
  await press(page.getByRole('button', { name: 'ARRI' }));
  await what.selectOption('Cam 6');
  // The operator sees at once what was chosen, long before vswitcher has it.
  await page.waitForTimeout(50);
  expect(await what.inputValue()).toBe('cam6');
  await expect.poll(async () => (await vswitcher.state()).views.shading.areas[2]).toMatchObject({
    cols: 4,
    fields: [{ source: 'cam1' }, { source: 'cam2' }, {}, {}, { source: 'cam6', falseColor: 'arri' }, { source: 'program' }, {}, {}],
  });
  await expect(what).toHaveValue('cam6');
});

test('a disk that hangs hides nothing that others change', async ({ page, vswitcher, press }) => {
  vswitcher.hangDisk();
  await press(page.getByRole('link', { name: 'Nastavenia' }));
  await press(page.getByRole('link', { name: /^Rozloženie obrazov/ }));
  await press(page.getByRole('button', { name: 'Obraz pre shading' }));
  const area = page.locator('.area').nth(2);
  await press(area.getByRole('button').nth(2));
  await press(page.getByRole('button', { name: 'ARRI' }));
  await expect.poll(async () => (await vswitcher.state()).views.shading.areas[2].fields[2].falseColor).toBe('arri');
  // Somebody else divides the same area meanwhile.
  await vswitcher.command('views/shading/divide', { area: 2, cols: 3, rows: 2 });
  await expect(area.getByRole('button')).toHaveCount(6, { timeout: 1000 });
  await page.getByLabel('V poli je').selectOption('Cam 6');
  await expect.poll(async () => (await vswitcher.state()).views.shading.areas[2].fields[3]).toMatchObject({
    source: 'cam6',
    falseColor: 'arri',
  });
  // And the operator hears that a restart would bring the old layout back.
  await press(page.getByRole('link', { name: 'Ovládanie' }));
  await expect(page.getByRole('alert')).toContainText('neukladajú na disk', { timeout: 10_000 });
});

test('after a refused division the same field is picked', async ({ page, vswitcher, press }) => {
  await page.routeWebSocket(/\/api\/v1\/ws$/, (socket) => {
    const server = socket.connectToServer();
    socket.onMessage((message) => server.send(message.toString().replace('"shading"', '"nothing"')));
  });
  await page.goto(`${vswitcher.address}/#rozlozenie`);
  await page.reload();
  await press(page.getByRole('button', { name: 'Obraz pre shading' }));
  const area = page.locator('.area').nth(2);
  await press(area.getByRole('button').nth(2));
  const what = page.getByLabel('V poli je');
  await expect(what).toHaveValue('cam3');
  await press(page.getByRole('button', { name: 'Stĺpce v tejto časti: viac' }));
  await expect(page.getByRole('status')).toHaveText(/nepodaril|neodpovedá/);
  await expect(area.getByRole('button')).toHaveCount(4);
  await expect(what).toHaveValue('cam3');
  await expect(area.getByRole('button').nth(2)).toHaveAttribute('aria-pressed', 'true');
});

test('a change of one field leaves the others to everybody else', async ({ page, vswitcher, press }) => {
  let hold = async () => {};
  await page.goto(`${vswitcher.address}/#rozlozenie`);
  await slow(page, () => hold());
  await press(page.getByRole('button', { name: 'Obraz pre shading' }));
  await press(page.locator('.area').nth(2).getByRole('button').nth(1));
  // The Stream Deck changes the false colour of another field while this change is on its way.
  hold = () => vswitcher.command('views/shading/false-color', { area: 1, field: 0, falseColor: 'spectrum' });
  await page.getByLabel('V poli je').selectOption('Cam 6');
  const field = async (area: number, field: number) => (await vswitcher.state()).views.shading.areas[area].fields[field];
  await expect.poll(async () => (await field(2, 1)).source).toBe('cam6');
  expect((await field(1, 0)).falseColor).toBe('spectrum');
});

test('what is written after the changes were thrown away is kept', async ({ page, press }) => {
  await press(page.getByRole('link', { name: 'Nastavenia' }));
  await press(page.getByText('Názvy zdrojov'));
  await page.getByLabel('cam1', { exact: true }).fill('Prvá');
  await page.route('**/api/v1/settings', async (route) => {
    await new Promise((resolve) => setTimeout(resolve, 600));
    await route.continue();
  });
  await press(page.getByRole('button', { name: 'Zahodiť zmeny' }));
  await expect(page.getByLabel('cam1', { exact: true })).toHaveValue('Cam 1');
  await page.getByLabel('cam2', { exact: true }).fill('Druhá');
  await page.waitForTimeout(1000);
  await expect(page.getByLabel('cam2', { exact: true })).toHaveValue('Druhá');
});

test('whoever leaves the settings while they are being saved breaks nothing', async ({ page, vswitcher, press }) => {
  await page.goto(`${vswitcher.address}/#nastavenia`);
  await slow(page, () => pause(400));
  await press(page.getByText('Názvy zdrojov'));
  await page.getByLabel('cam2', { exact: true }).fill('Bočná');
  await press(page.getByRole('button', { name: 'Uložiť' }));
  await press(page.getByRole('link', { name: 'Ovládanie' }));
  await expect(page.getByRole('button', { name: 'Bočná' })).toBeVisible();
  await expect(page.getByRole('status')).toHaveText('Zmeny platia');
  // The page says it in its console when something broke.
  await page.waitForTimeout(600);
});

test('the keyboard of a phone changes nothing in an address', async ({ page, vswitcher, press }) => {
  await press(page.getByRole('link', { name: 'Nastavenia' }));
  await press(page.getByText('Stránky a NDI zdroje'));
  const bible = page.getByLabel('Bible', { exact: true });
  await expect(bible).toHaveAttribute('autocapitalize', 'none');
  await expect(bible).toHaveAttribute('autocorrect', 'off');
  // And who begins it with a capital letter is right too.
  await bible.fill('Http://bible.example/');
  await press(page.getByRole('button', { name: 'Uložiť' }));
  await expect(page.getByRole('status')).toHaveText('Zmeny platia');
  const { addresses } = await vswitcher.settings();
  expect(addresses).toContainEqual(expect.objectContaining({ id: 'bible', address: 'Http://bible.example/' }));
});

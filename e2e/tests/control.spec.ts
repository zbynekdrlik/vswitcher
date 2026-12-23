import { expect, test } from '../vswitcher.ts';

test('a tap puts a source in preview, and Strih and Prelínačka in program', async ({ page, vswitcher, press }) => {
  const preview = page.getByLabel('Náhľad', { exact: true });
  const program = page.getByLabel('Program', { exact: true });
  await press(page.getByRole('button', { name: 'Cam 5', exact: true }));
  await expect(preview).toContainText('Cam 5');
  await expect(page.getByRole('button', { name: 'Cam 5', exact: true })).toHaveClass(/preview/);
  expect((await vswitcher.state()).preview).toBe('cam5');

  await press(page.getByRole('button', { name: 'Strih' }));
  await expect(program).toContainText('Cam 5');
  await expect(page.getByRole('button', { name: 'Cam 5', exact: true })).toHaveClass(/program/);
  expect((await vswitcher.state()).program).toBe('cam5');

  await press(page.getByRole('button', { name: 'Moderatori', exact: true }));
  await expect(preview).toContainText('Moderatori');
  await press(page.getByRole('button', { name: 'Prelínačka' }));
  await expect(program).toContainText('Moderatori');
  await expect.poll(async () => (await vswitcher.state()).transition).toMatchObject({ active: false, kind: 'fade' });
});

test('each layer of CG has its own switch', async ({ page, vswitcher, press }) => {
  const presenter = page.getByRole('button', { name: /CG Presenter/ });
  const spProgram = page.getByRole('button', { name: /CG SP-program/ });
  await press(presenter);
  await expect(presenter).toContainText('v programe');
  await expect(spProgram).toContainText('vypnuté');
  await press(presenter);
  await expect(presenter).toContainText('vypnuté');
  await press(spProgram);
  await expect(spProgram).toContainText('v programe');
  expect((await vswitcher.state()).cg).toMatchObject({ presenter: { state: 'off' }, 'sp-program': { state: 'on' } });
});

test('what another client does is seen at once', async ({ page, vswitcher }) => {
  await vswitcher.command('program', { source: 'cam7', kind: 'cut' });
  await expect(page.getByLabel('Program', { exact: true })).toContainText('Cam 7');
  await vswitcher.signal('cam6', 'lost');
  await expect(page.getByRole('alert')).toContainText('Cam 6 nemá obraz');
  await expect(page.getByRole('button', { name: /Cam 6/ })).toContainText('bez obrazu');
  await vswitcher.signal('cam6', 'ok');
  await expect(page.getByRole('alert')).toBeEmpty();
});

test('the cameras for Moderatori, shading and the cameramen are chosen', async ({ page, vswitcher, press }) => {
  const choose = async (row: RegExp, name: string) => {
    await press(page.getByRole('button', { name: row }));
    await press(page.getByRole('group').getByRole('button', { name, exact: true }));
    await expect(page.getByRole('button', { name: row })).toContainText(name);
    await expect(page.getByRole('group')).toHaveCount(0);
  };
  await choose(/^Kamera Moderatori/, 'Cam 6');
  await choose(/^Obraz pre shading/, 'Program');
  await press(page.getByRole('button', { name: /^Kameramani vidia kameru 4/ }));
  await expect(page.getByRole('button', { name: /^Kameramani vidia kameru 4/ })).toContainText('áno');
  expect(await vswitcher.state()).toMatchObject({
    moderatori: { camera: 'cam6' },
    grading: { source: 'program' },
    crew: { cam4: true },
  });
});

test('one press starts the recording of the program, and only a second one ends it', async ({ page, vswitcher, press }) => {
  await press(page.getByRole('button', { name: /^Nahrávať program/ }));
  const row = page.getByRole('button', { name: /^Program sa nahráva/ });
  await expect(row).toContainText(/00:00:0[1-9]/);
  await press(row);
  const sure = page.getByRole('button', { name: /^Naozaj zastaviť/ });
  await expect(sure).toBeVisible();
  expect((await vswitcher.state()).recording.active).toBe(true);
  // Whoever pressed it by mistake waits.
  await expect(row).toBeVisible();
  await press(row);
  await expect(sure).toBeVisible();
  await page.waitForTimeout(700);
  await press(sure);
  await expect(page.getByRole('button', { name: /^Nahrávať program/ })).toBeVisible();
  expect((await vswitcher.state()).recording.active).toBe(false);
});

test('a double tap ends no recording', async ({ page, vswitcher }) => {
  await vswitcher.command('recording', { active: true });
  const row = page.getByRole('button', { name: /^Program sa nahráva/ });
  await expect(row).toContainText(/00:00:0[1-9]/);
  await page.locator('button.records').dblclick();
  await expect(page.getByRole('button', { name: /^Naozaj zastaviť/ })).toBeVisible();
  await expect(row).toBeVisible();
  expect((await vswitcher.state()).recording.active).toBe(true);
});

test('the time of a recording is right on a phone with a wrong clock', async ({ page, vswitcher }) => {
  await page.addInitScript(() => {
    const now = Date.now;
    Date.now = () => now() + 600_000;
  });
  await page.reload();
  await vswitcher.command('recording', { active: true });
  await expect(page.getByRole('button', { name: /^Program sa nahráva/ })).toContainText(/00:00:0[1-9]/);
});

test('more cameras are recorded alone', async ({ page, vswitcher, press }) => {
  const row = page.getByRole('button', { name: /^Nahrávať samotnú kameru/ });
  await expect(row).toContainText('žiadnu');
  await press(row);
  const cameras = page.getByRole('group', { name: 'Nahrávať samotnú kameru' });
  await press(cameras.getByRole('button', { name: 'Cam 2' }));
  await press(cameras.getByRole('button', { name: 'Cam 4' }));
  await expect(row).toContainText('Cam 2, Cam 4');
  // Nobody stops it by one wrong press.
  await press(cameras.getByRole('button', { name: 'Cam 2' }));
  await expect(cameras.getByRole('button', { name: 'Cam 2' })).toContainText('naozaj zastaviť?');
  await expect(row).toContainText('Cam 2, Cam 4');
  await page.waitForTimeout(700);
  await press(cameras.getByRole('button', { name: 'Cam 2' }));
  await expect(row).toContainText(/kameru\s*Cam 4$/);
  await expect.poll(async () => (await vswitcher.state()).cameraRecordings.cam4.active).toBe(true);
});

test('the buttons are arranged for everybody', async ({ page, vswitcher, press }) => {
  await press(page.getByRole('button', { name: 'Upraviť tlačidlá' }));
  await press(page.getByRole('button', { name: 'Bible: ukázať' }));
  await expect(page.getByRole('button', { name: 'Bible', exact: true })).toBeVisible();
  await press(page.getByRole('button', { name: 'Cam 1: neskôr' }));
  await press(page.getByRole('button', { name: 'Cam 7: skryť' }));
  const order = ['cam2', 'cam1', 'cam3', 'cam4', 'cam5', 'cam6', 'moderatori', 'bible'];
  await expect.poll(async () => (await vswitcher.state()).buttons).toEqual(order);
  await page.reload();
  const tiles = page.getByRole('region', { name: 'Zdroje' }).getByRole('button');
  await expect(tiles).toHaveText(['Cam 2', 'Cam 1', 'Cam 3', 'Cam 4', 'Cam 5', 'Cam 6', 'Moderatori', 'Bible']);
});

test('quick presses on a slow line are all kept', async ({ page, vswitcher, press }) => {
  await page.route('**/api/v1/settings', async (route) => {
    await new Promise((resolve) => setTimeout(resolve, 400));
    await route.continue();
  });
  await press(page.getByRole('button', { name: 'Upraviť tlačidlá' }));
  await press(page.getByRole('button', { name: 'Cam 1: neskôr' }));
  await press(page.getByRole('button', { name: 'Cam 7: skryť' }));
  await press(page.getByRole('button', { name: 'Cam 1: neskôr' }));
  const order = ['cam2', 'cam3', 'cam1', 'cam4', 'cam5', 'cam6', 'moderatori'];
  await expect.poll(async () => (await vswitcher.state()).buttons).toEqual(order);
});

test('a source is moved further by the same key', async ({ page, vswitcher }) => {
  await page.getByRole('button', { name: 'Upraviť tlačidlá' }).click();
  const later = page.getByRole('button', { name: 'Cam 1: neskôr' });
  await later.focus();
  for (const place of [1, 2, 3]) {
    await page.keyboard.press('Enter');
    await expect.poll(async () => (await vswitcher.state()).buttons.indexOf('cam1')).toBe(place);
    await expect(later).toBeFocused();
  }
});

test('what is on air is also said in words', async ({ page }) => {
  await expect(page.getByRole('button', { name: 'Cam 1', exact: true })).toHaveAccessibleDescription('v programe');
  await expect(page.getByRole('button', { name: 'Cam 2', exact: true })).toHaveAccessibleDescription('v náhľade');
  await expect(page.getByRole('button', { name: 'Cam 3', exact: true })).toHaveAccessibleDescription('');
});

test('a notice stops no press', async ({ page, vswitcher, press }) => {
  await vswitcher.signal('cam2', 'lost');
  await press(page.getByRole('button', { name: 'Strih' }));
  const notice = page.getByRole('status');
  await expect(notice).not.toBeEmpty();
  const isHit = await notice.evaluate((notice) => {
    const { x, y, width, height } = notice.getBoundingClientRect();
    return document.elementFromPoint(x + width / 2, y + height / 2) === notice;
  });
  expect(isHit).toBe(false);
});

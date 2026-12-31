import { expect, pause, slow, test } from '../vswitcher.ts';

test('a tap puts a source in preview, and Cut and Fade in program', async ({ page, vswitcher, press }) => {
  const preview = page.getByLabel('Náhľad', { exact: true });
  const program = page.getByLabel('Program', { exact: true });
  await press(page.getByRole('button', { name: 'Cam 5', exact: true }));
  await expect(preview).toContainText('Cam 5');
  await expect(page.getByRole('button', { name: 'Cam 5', exact: true })).toHaveClass(/preview/);
  expect((await vswitcher.state()).preview).toBe('cam5');

  await press(page.getByRole('button', { name: 'Cut', exact: true }));
  await expect(program).toContainText('Cam 5');
  await expect(page.getByRole('button', { name: 'Cam 5', exact: true })).toHaveClass(/program/);
  expect((await vswitcher.state()).program).toBe('cam5');

  await press(page.getByRole('button', { name: 'Moderatori', exact: true }));
  await expect(preview).toContainText('Moderatori');
  await press(page.getByRole('button', { name: 'Fade', exact: true }));
  await expect(program).toContainText('Moderatori');
  await expect.poll(async () => (await vswitcher.state()).transition).toMatchObject({ active: false, kind: 'fade' });
});

test('Cut is not red, which is only what is on air', async ({ page }) => {
  const colour = (name: string) =>
    page.getByRole('button', { name, exact: true }).evaluate((button) => getComputedStyle(button).backgroundColor);
  await expect(page.getByRole('button', { name: 'Cam 1', exact: true })).toHaveClass(/program/);
  expect(await colour('Cut')).toBe(await colour('Fade'));
  expect(await colour('Cut')).not.toBe(await colour('Cam 1'));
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
  await expect(page.getByRole('button', { name: /^Cam 6/ })).toContainText('bez obrazu');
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
  // Beside the time of the program it is seen without looking for it.
  const program = page.getByRole('button', { name: /^(Nahrávať program|Program sa nahráva)/ });
  await expect(program).not.toContainText('Cam 4');
  await press(program);
  await expect(program).toContainText(/00:00:0\d \+ Cam 4$/);
});

test('it is said which cameras begin with the program', async ({ page, vswitcher, press }) => {
  const row = page.getByRole('button', { name: /^Nahrávať samotnú kameru/ });
  await expect(row).toContainText(/žiadnu$/);
  await vswitcher.setSettings({ ...(await vswitcher.settings()), recordWithProgram: ['cam6', 'cam7'] });
  await expect(row).toContainText(/začnú s programom: Cam 6, Cam 7$/);
  await expect(row).not.toContainText('žiadnu');
  await press(page.getByRole('button', { name: /^Nahrávať program/ }));
  await expect(row).toContainText(/kameru\s*Cam 6, Cam 7$/);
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
  await slow(page, () => pause(400));
  await press(page.getByRole('button', { name: 'Upraviť tlačidlá' }));
  await press(page.getByRole('button', { name: 'Cam 1: neskôr' }));
  await press(page.getByRole('button', { name: 'Cam 7: skryť' }));
  await press(page.getByRole('button', { name: 'Cam 1: neskôr' }));
  const order = ['cam2', 'cam3', 'cam1', 'cam4', 'cam5', 'cam6', 'moderatori'];
  await expect.poll(async () => (await vswitcher.state()).buttons).toEqual(order);
});

test('the answer to a press takes away nothing that was pressed after it', async ({ page, vswitcher, press }) => {
  let isHeld = false;
  const held: (() => void)[] = [];
  await slow(page, () => new Promise((go) => void (isHeld ? held.push(go) : go())));
  await press(page.getByRole('button', { name: 'Upraviť tlačidlá' }));
  isHeld = true;
  await press(page.getByRole('button', { name: 'Cam 1: neskôr' }));
  await press(page.getByRole('button', { name: 'Cam 7: skryť' }));
  await expect.poll(() => held.length).toBe(2);
  held.shift()?.();
  await expect.poll(async () => (await vswitcher.state()).buttons.indexOf('cam1')).toBe(1);
  // It comes after the answer to the first one.
  await vswitcher.command('preview', { source: 'cam3' });
  await expect(page.getByLabel('Náhľad', { exact: true })).toContainText('Cam 3');
  await expect(page.getByRole('button', { name: 'Cam 7: ukázať' })).toBeVisible();
  await press(page.getByRole('button', { name: 'Cam 1: neskôr' }));
  await expect.poll(() => held.length).toBe(2);
  for (const go of held) go();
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
  await press(page.getByRole('button', { name: 'Cut', exact: true }));
  const notice = page.getByRole('status');
  await expect(notice).not.toBeEmpty();
  const isHit = await notice.evaluate((notice) => {
    const { x, y, width, height } = notice.getBoundingClientRect();
    return document.elementFromPoint(x + width / 2, y + height / 2) === notice;
  });
  expect(isHit).toBe(false);
});

test('a notice never lies over something that changes the program', async ({ page, vswitcher, press }) => {
  await press(page.getByRole('button', { name: /^Nahrávať samotnú kameru/ }));
  await press(page.getByRole('button', { name: 'Upraviť tlačidlá' }));
  await vswitcher.signal('cam2', 'lost');
  await press(page.getByRole('button', { name: 'Cut', exact: true }));
  const notice = page.getByRole('status');
  await expect(notice).not.toBeEmpty();
  const under = await notice.evaluate((notice) => {
    const seen = new Set<string>();
    for (let top = 0; top < document.body.scrollHeight; top += 20) {
      window.scrollTo(0, top);
      const { x, y, width, height } = notice.getBoundingClientRect();
      for (const down of [1, height / 2, height - 1]) {
        for (const right of [0.02, 0.25, 0.5, 0.75, 0.98]) {
          const button = document.elementFromPoint(x + width * right, y + down)?.closest('main button');
          if (button) seen.add(button.textContent ?? '');
        }
      }
    }
    return [...seen];
  });
  expect(under).toEqual([]);
});

test('nothing moves under the finger when something comes or goes', async ({ page, vswitcher }) => {
  const settings = await vswitcher.settings();
  settings.names[4].name = 'Kamera na žeriave nad celým pódiom vľavo';
  await vswitcher.setSettings(settings);
  await expect(page.getByRole('button', { name: /^Kamera na žeriave/ })).toBeVisible();
  const cut = page.getByRole('button', { name: 'Cut', exact: true });
  const before = await cut.boundingBox();
  await vswitcher.signal('cam5', 'lost');
  await expect(page.getByRole('alert')).toContainText('pódiom vľavo nemá obraz');
  expect(await cut.boundingBox()).toEqual(before);
  await vswitcher.command('program', { source: 'cam5', kind: 'cut' });
  await expect(page.getByLabel('Program', { exact: true })).toContainText('Kamera na žeriave');
  expect(await cut.boundingBox()).toEqual(before);
});

test('the cameras of Moderatori stay under the finger when an alert comes', async ({ page, vswitcher }) => {
  await page.getByRole('button', { name: /^Kamera Moderatori/ }).click();
  const camera = page.getByRole('group').getByRole('button', { name: 'Cam 5' });
  const before = await camera.boundingBox();
  await vswitcher.signal('cam3', 'lost');
  await expect(page.getByRole('alert')).toContainText('Cam 3 nemá obraz');
  expect(await camera.boundingBox()).toEqual(before);
});

test('that the connection is lost is said as clearly as any other alert', async ({ page, network }) => {
  await page.goto(network.address);
  await expect(page.getByRole('button', { name: 'Cut', exact: true })).toBeVisible();
  network.hold();
  const alert = page.getByRole('alert').getByText('Bez spojenia');
  await expect(alert).toBeVisible();
  const opacity = await alert.evaluate((alert) => {
    let seen = 1;
    for (let it: Element | null = alert; it; it = it.parentElement) seen *= Number(getComputedStyle(it).opacity);
    return seen;
  });
  expect(opacity).toBe(1);
});

test('quick taps, however many, end no recording', async ({ page, vswitcher }) => {
  await vswitcher.command('recording', { active: true });
  await expect(page.getByRole('button', { name: /^Program sa nahráva/ })).toContainText(/00:00:0[1-9]/);
  const { since } = (await vswitcher.state()).recording;
  await page.locator('button.records').evaluate(async (row: HTMLElement) => {
    for (let n = 0; n < 5; n++) {
      row.click();
      await new Promise((resolve) => setTimeout(resolve, 300));
    }
  });
  await expect(page.getByRole('button', { name: /^Naozaj zastaviť/ })).toBeVisible();
  // It is still the same one.
  expect((await vswitcher.state()).recording).toMatchObject({ active: true, since });
});

test('each question waits its whole time for the answer', async ({ page, vswitcher }) => {
  await vswitcher.command('recording', { active: true });
  const row = page.locator('button.records');
  const sure = page.getByRole('button', { name: /^Naozaj zastaviť/ });
  await row.click();
  await expect(sure).toBeVisible();
  await page.waitForTimeout(700);
  await row.click();
  await page.getByRole('button', { name: /^Nahrávať program/ }).click();
  await expect(row).toBeVisible();
  await page.waitForTimeout(2000);
  await row.click();
  await expect(sure).toBeVisible();
  // The time of the first question is over by now.
  await page.waitForTimeout(2000);
  await expect(sure).toBeVisible();
  await expect(sure).toHaveCount(0);
});

test('the keyboard stays where something was chosen or hidden', async ({ page, vswitcher }) => {
  const row = page.getByRole('button', { name: /^Kamera Moderatori/ });
  await row.click();
  await page.getByRole('group').getByRole('button', { name: 'Cam 6' }).focus();
  await page.keyboard.press('Enter');
  await expect(row).toContainText('Cam 6');
  await expect(row).toBeFocused();
  await page.getByRole('button', { name: 'Upraviť tlačidlá' }).click();
  await page.getByRole('button', { name: 'Cam 7: skryť' }).focus();
  await page.keyboard.press('Enter');
  await expect.poll(async () => (await vswitcher.state()).buttons).not.toContain('cam7');
  await expect(page.getByRole('button', { name: 'Cam 7: ukázať' })).toBeFocused();
});

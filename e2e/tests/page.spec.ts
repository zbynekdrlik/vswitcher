import { expect, test } from '../vswitcher.ts';

test('without a connection the page says so, and it comes back by itself', async ({ page, context, press }) => {
  // The browser is told that it has no network, which ends no connection that is open, so the page is loaded
  // with one that can be cut.
  let cut = () => {};
  let isCut = false;
  await page.routeWebSocket(/\/api\/v1\/ws$/, (socket) => {
    if (isCut) {
      void socket.close();
      return;
    }
    const server = socket.connectToServer();
    cut = () => {
      isCut = true;
      void socket.close();
      void server.close();
    };
  });
  await page.reload();
  await expect(page.getByLabel('Program', { exact: true })).toContainText('Cam 1');
  cut();
  await expect(page.getByRole('alert')).toContainText('Bez spojenia s vswitcherom');
  await press(page.getByRole('button', { name: 'Cam 5', exact: true }));
  await expect(page.getByRole('status')).toHaveText('vswitcher neodpovedá');
  isCut = false;
  await expect(page.getByRole('alert')).toBeEmpty();
  // What was pressed meanwhile is not done later.
  await expect(page.getByLabel('Náhľad', { exact: true })).toContainText('Cam 2');
  expect(context.pages()).toHaveLength(1);
});

test('the page says that vswitcher is switched off, and shows it when it is on again', async ({ page, vswitcher }) => {
  // The server answers also then, but it closes the connection: there is nobody who could say something.
  let isOff = true;
  let isBroken = false;
  let tries = 0;
  await page.route('**/api/status', async (route) => {
    if (isBroken) {
      await route.fulfill({ contentType: 'text/html', body: '<h1>Bad gateway</h1>' });
      return;
    }
    const status = await (await fetch(`${vswitcher.address}/api/status`)).json();
    await route.fulfill({ json: { ...status, state: isOff ? 'off' : 'on' } });
  });
  const open = new Set<() => void>();
  await page.routeWebSocket(/\/api\/v1\/ws$/, (socket) => {
    tries += 1;
    if (isOff) {
      void socket.close();
      return;
    }
    socket.connectToServer();
    open.add(() => void socket.close());
  });
  await page.reload();
  await expect(page.getByText('vswitcher je vypnutý')).toBeVisible();
  await expect(page.locator('.who')).toContainText('strih-test');
  await expect(page.locator('#version')).toContainText('v');
  // It does not ask all the time: the page may stay open for days.
  tries = 0;
  await page.waitForTimeout(3000);
  expect(tries).toBeLessThanOrEqual(2);

  // Somebody on the way answers in the place of vswitcher. Then nobody knows how it is.
  isBroken = true;
  await expect(page.getByText('Pripájam sa')).toBeVisible();
  isBroken = false;
  await expect(page.getByText('vswitcher je vypnutý')).toBeVisible();

  isOff = false;
  await expect(page.getByLabel('Program', { exact: true })).toContainText('Cam 1');
  await expect(page.getByText('vswitcher je vypnutý')).toBeHidden();

  // It is switched off while the page is open.
  isOff = true;
  for (const close of open) close();
  await expect(page.getByRole('alert')).toContainText('vswitcher je vypnutý');
});

test('a connection that never opens is given up', async ({ page }) => {
  let tries = 0;
  await page.routeWebSocket(/\/api\/v1\/ws$/, async (socket) => {
    tries += 1;
    if (tries === 1) await new Promise(() => {});
    socket.connectToServer();
  });
  await page.reload();
  await expect(page.getByLabel('Program', { exact: true })).toContainText('Cam 1', { timeout: 10_000 });
  expect(tries).toBe(2);
});

test('what is pressed while the network stands still is not done later', async ({ page, vswitcher, network, press }) => {
  await page.goto(network.address);
  await press(page.getByRole('button', { name: 'Cam 5', exact: true }));
  await expect(page.getByLabel('Náhľad', { exact: true })).toContainText('Cam 5');
  network.hold();
  await press(page.getByRole('button', { name: 'Cut', exact: true }));
  await expect(page.getByRole('alert')).toContainText('Bez spojenia');
  // It may have been done, so the operator hears that nobody has answered.
  await expect(page.getByRole('status')).toHaveText('vswitcher neodpovedá');
  await page.waitForTimeout(1500);
  network.release();
  await expect(page.getByRole('alert')).toBeEmpty();
  await expect(page.getByLabel('Program', { exact: true })).toContainText('Cam 1');
  expect((await vswitcher.state()).program).toBe('cam1');
});

test('no layout and no setting is changed after the page has given it up', async ({ page, vswitcher, network, press }) => {
  await page.goto(`${network.address}/#rozlozenie`);
  await press(page.locator('.area').nth(2).getByRole('button').first());
  const what = page.getByLabel('V poli je');
  await expect(what).toHaveValue('cam1');
  network.hold();
  await what.selectOption('Cam 7');
  await expect(page.getByRole('alert')).toContainText('Bez spojenia');
  await expect(page.getByRole('status')).toHaveText('vswitcher neodpovedá');
  await expect(what).toHaveValue('cam1');
  await page.waitForTimeout(1500);
  network.release();
  await expect(page.getByRole('alert')).toBeEmpty();

  await press(page.getByRole('link', { name: '← Nastavenia' }));
  await press(page.getByText('Časy a kvalita'));
  await page.getByLabel('Fade zdrojov (s)').fill('0,8');
  network.hold();
  await press(page.getByRole('button', { name: 'Uložiť' }));
  await expect(page.getByRole('alert')).toContainText('Bez spojenia');
  await page.waitForTimeout(1500);
  network.release();
  await expect(page.getByRole('alert')).toBeEmpty();
  // What was written is not lost, and it can be sent again.
  await expect(page.getByRole('button', { name: 'Uložiť' })).toBeEnabled();
  await page.waitForTimeout(500);
  const state = await vswitcher.state();
  expect(state.views.multiview.areas[2].fields[0].source).toBe('cam1');
  expect(state.fades.sourcesMs).toBe(500);
});

test('settings are not changed while there is no connection', async ({ page, vswitcher, network, press }) => {
  await page.goto(`${network.address}/#rozlozenie`);
  await press(page.locator('.area').nth(2).getByRole('button').first());
  const what = page.getByLabel('V poli je');
  await expect(what).toHaveValue('cam1');
  network.hold();
  await expect(page.getByRole('alert')).toContainText('Bez spojenia');
  await what.selectOption('Cam 7');
  await expect(page.getByRole('status')).toHaveText('vswitcher neodpovedá');
  await expect(what).toHaveValue('cam1');
  network.release();
  await expect(page.getByRole('alert')).toBeEmpty();
  await expect(what).toHaveValue('cam1');
  expect((await vswitcher.state()).views.multiview.areas[2].fields[0].source).toBe('cam1');
});

test('a connection that goes silent is given up', async ({ page }) => {
  let tries = 0;
  let isSilent = false;
  await page.routeWebSocket(/\/api\/v1\/ws$/, (socket) => {
    tries += 1;
    if (isSilent) {
      void socket.close();
      return;
    }
    socket.connectToServer().onMessage((message) => {
      if (!isSilent) socket.send(message);
    });
  });
  await page.reload();
  await expect(page.getByLabel('Program', { exact: true })).toContainText('Cam 1');
  isSilent = true;
  await expect(page.getByRole('alert')).toContainText('Bez spojenia');
  isSilent = false;
  await expect(page.getByRole('alert')).toBeEmpty();
  expect(tries).toBeGreaterThan(1);
});

test('after a change that was lost the whole state comes again', async ({ page, vswitcher }) => {
  let isLost = false;
  await page.routeWebSocket(/\/api\/v1\/ws$/, (socket) => {
    socket.connectToServer().onMessage((message) => {
      if (!isLost && message.toString().includes('"type":"change"')) isLost = true;
      else socket.send(message);
    });
  });
  await page.reload();
  await expect(page.getByLabel('Program', { exact: true })).toContainText('Cam 1');
  await vswitcher.command('program', { source: 'cam7', kind: 'cut' });
  // The next one shows that something is missing.
  await vswitcher.command('preview', { source: 'cam3' });
  await expect(page.getByLabel('Náhľad', { exact: true })).toContainText('Cam 3');
  await expect(page.getByLabel('Program', { exact: true })).toContainText('Cam 7');
  expect(isLost).toBe(true);
});

test('a phone that slept shows no old state as a true one', async ({ page }) => {
  const alert = await page.evaluate(async () => {
    const now = Date.now;
    Date.now = () => now() + 60_000;
    document.dispatchEvent(new Event('visibilitychange', { bubbles: true }));
    await new Promise((resolve) => setTimeout(resolve, 0));
    return document.querySelector('[role=alert]')?.textContent;
  });
  expect(alert).toContain('Bez spojenia');
  await expect(page.getByRole('alert')).toBeEmpty();
});

test('an answer that came while the page stood still is not told as missing', async ({ page, vswitcher, network }) => {
  // A real connection, so the answer waits in the browser and not in Playwright.
  await page.goto(network.address);
  await expect(page.getByLabel('Program', { exact: true })).toContainText('Cam 1');
  // Late enough for the page to stand still by then.
  network.delay = 200;
  await page.getByRole('button', { name: 'Cut', exact: true }).evaluate(async (button) => {
    (button as HTMLElement).click();
    await new Promise((resolve) => setTimeout(resolve, 50));
    // As long as it takes until the page gives a connection up.
    for (const end = Date.now() + 3500; Date.now() < end; );
  });
  await expect(page.getByLabel('Program', { exact: true })).toContainText('Cam 2');
  await expect(page.getByRole('alert')).toBeEmpty();
  expect(await page.getByRole('status').textContent()).toBe('');
  expect((await vswitcher.state()).program).toBe('cam2');
});

test('what vswitcher says about a command is read', async ({ page, vswitcher, press }) => {
  await page.routeWebSocket(/\/api\/v1\/ws$/, (socket) => {
    const server = socket.connectToServer();
    socket.onMessage((message) => server.send(message.toString().replace('cam5', 'cam55')));
  });
  await page.reload();
  const status = page.getByRole('status');
  await press(page.getByRole('button', { name: 'Cam 5', exact: true }));
  await expect(status).toHaveText('Príkaz sa nepodaril');
  await vswitcher.signal('cam2', 'lost');
  await press(page.getByRole('button', { name: 'Cut', exact: true }));
  await expect(status).toHaveText('Zdroj v programe nemá obraz');
});

test('who has to sign in again gets the page for it', async ({ browser, access }) => {
  // A page of its own, because the browser writes into the console that its connection was refused.
  const page = await (await browser.newContext()).newPage();
  await page.goto(access.address);
  const program = page.getByLabel('Program', { exact: true });
  await expect(program).toContainText('Cam 1');
  access.isSignedIn = false;
  access.cut();
  await expect(page.getByRole('alert')).toContainText('Bez spojenia');
  await expect.poll(() => access.isSignedIn).toBe(true);
  await expect(program).toContainText('Cam 1');
  await expect(page.getByRole('alert')).toBeEmpty();
});

test('a sign-in that runs out is noticed also while the connection lives', async ({ browser, access }) => {
  const page = await (await browser.newContext()).newPage();
  await page.goto(access.address);
  await expect(page.getByLabel('Program', { exact: true })).toContainText('Cam 1');
  access.isSignedIn = false;
  await page.getByRole('link', { name: 'Nastavenia' }).click();
  await expect.poll(() => access.isSignedIn).toBe(true);
  // It is opened where it was.
  await expect(page.getByText('Časy a kvalita')).toBeVisible();
});

test('a sign-in that does not help loads the page once, and not again and again', async ({ browser, access }) => {
  const page = await (await browser.newContext()).newPage();
  let loads = 0;
  page.on('load', () => loads++);
  access.refused = '/api/status';
  await page.goto(access.address);
  await page.waitForTimeout(3000);
  expect(loads).toBeLessThanOrEqual(2);
  await expect(page.getByLabel('Program', { exact: true })).toContainText('Cam 1');
});

test('a vswitcher that is only away makes no page load again', async ({ browser, access }) => {
  const page = await (await browser.newContext()).newPage();
  await page.goto(access.address);
  await expect(page.getByLabel('Program', { exact: true })).toContainText('Cam 1');
  let loads = 0;
  page.on('load', () => loads++);
  access.close();
  await expect(page.getByRole('alert')).toContainText('Bez spojenia');
  await page.waitForTimeout(3000);
  expect(loads).toBe(0);
});

test('a page of an older version loads itself again, and only once', async ({ page }) => {
  let loads = 0;
  page.on('load', () => loads++);
  let restart = () => {};
  await page.routeWebSocket(/\/api\/v1\/ws$/, (socket) => {
    const server = socket.connectToServer();
    restart = () => {
      void socket.close();
      void server.close();
    };
  });
  await page.reload();
  await expect(page.getByLabel('Program', { exact: true })).toContainText('Cam 1');
  await expect(page.locator('#version')).not.toBeEmpty();
  expect(loads).toBe(1);
  await page.route('**/api/status', (route) => route.fulfill({ json: { version: '99.0.0' } }));
  restart();
  await expect.poll(() => loads).toBe(2);
  await expect(page.locator('#version')).toHaveText('v99.0.0');
  await page.waitForTimeout(1000);
  expect(loads).toBe(2);
});

test('the page can be installed', async ({ page, vswitcher }) => {
  const link = page.locator('link[rel=manifest]');
  // Behind Cloudflare Access it is given only to somebody who is signed in.
  await expect(link).toHaveAttribute('crossorigin', 'use-credentials');
  const answer = await page.request.get(vswitcher.address + (await link.getAttribute('href')));
  const manifest = await answer.json();
  expect(manifest).toMatchObject({ name: 'vswitcher', start_url: '/', display: 'standalone' });
  for (const { src, sizes } of manifest.icons) {
    const size = await page.evaluate(async (src) => {
      const image = new Image();
      image.src = src;
      await image.decode();
      return `${image.naturalWidth}x${image.naturalHeight}`;
    }, src);
    expect(size).toBe(sizes);
  }
  // The worker that installing needs starts only over https; here it is started by hand.
  const works = await page.evaluate(async () => {
    const worker = await navigator.serviceWorker.register('/sw.js');
    await navigator.serviceWorker.ready;
    return worker.active !== null && (await fetch('/api/status')).ok;
  });
  expect(works).toBe(true);
});

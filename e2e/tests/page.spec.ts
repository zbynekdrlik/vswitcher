import { createServer } from 'node:http';
import { connect, type AddressInfo } from 'node:net';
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
  await press(page.getByRole('button', { name: 'Strih' }));
  await expect(page.getByRole('alert')).toContainText('Bez spojenia');
  // It may have been done, so the operator hears that nobody has answered.
  await expect(page.getByRole('status')).toHaveText('vswitcher neodpovedá');
  await page.waitForTimeout(1500);
  network.release();
  await expect(page.getByRole('alert')).toBeEmpty();
  await expect(page.getByLabel('Program', { exact: true })).toContainText('Cam 1');
  expect((await vswitcher.state()).program).toBe('cam1');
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
  await press(page.getByRole('button', { name: 'Strih' }));
  await expect(status).toHaveText('Zdroj v programe nemá obraz');
});

test('who has to sign in again gets the page for it', async ({ page, vswitcher }) => {
  let isSignedIn = true;
  // As Cloudflare Access does it, and whoever comes to its page is signed in.
  const access = createServer(async (request, response) => {
    const go = (location: string) => response.writeHead(302, { location }).end();
    if (request.url === '/sign-in') {
      isSignedIn = true;
      go('/');
    } else if (!isSignedIn) {
      go('/sign-in');
    } else {
      const answer = await fetch(vswitcher.address + request.url);
      response.writeHead(answer.status, { 'content-type': answer.headers.get('content-type') ?? '' });
      response.end(Buffer.from(await answer.arrayBuffer()));
    }
  });
  access.on('upgrade', ({ url, rawHeaders }, socket) => {
    const { hostname, port } = new URL(vswitcher.address);
    const there = connect(Number(port), hostname);
    const headers = rawHeaders.map((word, n) => word + (n % 2 ? '\r\n' : ': ')).join('');
    there.write(`GET ${url} HTTP/1.1\r\n${headers}\r\n`);
    there.pipe(socket).pipe(there);
  });
  await new Promise<void>((resolve) => access.listen(0, '127.0.0.1', resolve));
  let leave = () => {};
  await page.routeWebSocket(/\/api\/v1\/ws$/, (socket) => {
    if (!isSignedIn) {
      void socket.close();
      return;
    }
    const there = socket.connectToServer();
    leave = () => {
      void there.close();
      void socket.close();
    };
  });
  await page.goto(`http://127.0.0.1:${(access.address() as AddressInfo).port}`);
  const program = page.getByLabel('Program', { exact: true });
  await expect(program).toContainText('Cam 1');
  isSignedIn = false;
  leave();
  await expect(page.getByRole('alert')).toContainText('Bez spojenia');
  await expect.poll(() => isSignedIn).toBe(true);
  await expect(program).toContainText('Cam 1');
  await expect(page.getByRole('alert')).toBeEmpty();
  access.close();
  access.closeAllConnections();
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

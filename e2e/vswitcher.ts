import { execFileSync, spawn } from 'node:child_process';
import { mkdtemp, readFile, rm } from 'node:fs/promises';
import { createServer as createSite } from 'node:http';
import { tmpdir } from 'node:os';
import { connect, createServer, type AddressInfo, type Server, type Socket } from 'node:net';
import path from 'node:path';
import type { Duplex } from 'node:stream';
import { createInterface } from 'node:readline';
import { test as base, expect, type Locator, type Page } from '@playwright/test';

export { expect };

/** The simulator: the real server and the real mixing logic, with pretended cameras. */
export class Vswitcher {
  constructor(readonly address: string, private readonly folder: string) {}

  async state() {
    const answer = await fetch(`${this.address}/api/v1/state`);
    return await answer.json();
  }

  /** How each camera comes. */
  async cameras(): Promise<{ camera: string; hasSignal?: boolean }[]> {
    const answer = await fetch(`${this.address}/api/v1/cameras`);
    return await answer.json();
  }

  /** What another client does meanwhile. */
  async command(name: string, body: object, method = 'POST'): Promise<void> {
    await this.ask(method, `/api/v1/${name}`, body);
  }

  async settings() {
    const answer = await fetch(`${this.address}/api/v1/settings`);
    return await answer.json();
  }

  async setSettings(settings: object): Promise<void> {
    await this.ask('PUT', '/api/v1/settings', settings);
  }

  async setView(view: string, layout: object): Promise<void> {
    await this.ask('PUT', `/api/v1/views/${view}`, layout);
  }

  async signal(source: string, signal: 'ok' | 'late' | 'lost' | 'off'): Promise<void> {
    await this.ask('PUT', `/sim/sources/${source}/signal`, { signal });
  }

  /** Begins to give a live picture: that of the multiview, or of a camera. */
  async card(picture = 'multiview'): Promise<Card> {
    return Card.at(this.folder, picture);
  }

  /** The same, but no picture ever comes. */
  async deadCard(): Promise<Card> {
    return Card.at(this.folder, 'multiview', false);
  }

  /** From now on nothing gets to its disk. */
  async hangDisk(): Promise<void> {
    const file = path.join(this.folder, 'vswitcher.new');
    // Whoever opens a pipe for writing waits until somebody reads it. The file is there as long as settings are written,
    // and that is so for a moment after the start too.
    await expect(() => execFileSync('mkfifo', [file], { stdio: 'pipe' })).toPass({ timeout: 10_000 });
  }

  private async ask(method: string, where: string, body: object): Promise<void> {
    const answer = await fetch(this.address + where, {
      method,
      headers: { 'content-type': 'application/json', 'x-client': 'e2e' },
      body: JSON.stringify(body),
    });
    expect(answer.ok, `${method} ${where}: ${await answer.text()}`).toBe(true);
  }
}

/** The network between the page and vswitcher. */
export class Network {
  /** How long everything is on its way, in ms. */
  delay = 0;
  private isHeld = false;
  private waiting: (() => void)[] = [];
  private constructor(readonly address: string, private readonly server: Server) {}

  static async to(vswitcher: Vswitcher): Promise<Network> {
    const target = new URL(vswitcher.address);
    const server = createServer((page) => {
      const there = connect(Number(target.port), target.hostname);
      for (const [from, into] of [[page, there], [there, page]] as const) {
        from.on('data', (data) => network.pass(() => into.destroyed || into.write(data)));
        from.on('end', () => network.pass(() => into.end()));
        from.on('error', () => network.pass(() => into.destroy()));
      }
    });
    await new Promise<void>((resolve) => server.listen(0, '127.0.0.1', resolve));
    const { port } = server.address() as AddressInfo;
    const network = new Network(`http://127.0.0.1:${port}`, server);
    return network;
  }

  /** It stands still. What is sent meanwhile comes later, as with TCP. */
  hold(): void {
    this.isHeld = true;
  }

  release(): void {
    this.isHeld = false;
    for (const act of this.waiting.splice(0)) act();
  }

  close(): void {
    this.server.close();
  }

  private pass(act: () => void): void {
    const arrive = () => {
      if (this.isHeld) this.waiting.push(act);
      else act();
    };
    if (this.delay) setTimeout(arrive, this.delay);
    else arrive();
  }
}

/** What stands before vswitcher in the internet, as Cloudflare Access does: whoever is not signed in is sent away. */
export class Access {
  isSignedIn = true;
  /** For this address nobody is ever signed in enough. */
  refused = '';
  private readonly open = new Set<Duplex>();
  private constructor(readonly address: string, readonly close: () => void) {}

  static async to(vswitcher: Vswitcher): Promise<Access> {
    const site = createSite(async (request, response) => {
      const go = (location: string) => response.writeHead(302, { location }).end();
      if (request.url === '/sign-in') {
        // Whoever comes here is signed in.
        access.isSignedIn = true;
        go('/');
      } else if (!access.isSignedIn || request.url === access.refused) {
        go('/sign-in');
      } else {
        const answer = await fetch(vswitcher.address + request.url);
        response.writeHead(answer.status, { 'content-type': answer.headers.get('content-type') ?? '' });
        response.end(Buffer.from(await answer.arrayBuffer()));
      }
    });
    site.on('upgrade', ({ url, rawHeaders }, page) => {
      if (!access.isSignedIn) {
        page.end('HTTP/1.1 302 Found\r\nlocation: /sign-in\r\ncontent-length: 0\r\n\r\n');
        return;
      }
      const { hostname, port } = new URL(vswitcher.address);
      const there = connect(Number(port), hostname);
      const headers = rawHeaders.map((word, n) => word + (n % 2 ? '\r\n' : ': ')).join('');
      there.write(`GET ${url} HTTP/1.1\r\n${headers}\r\n`);
      there.pipe(page).pipe(there);
      for (const end of [there, page]) end.on('error', () => {});
      access.open.add(page);
    });
    await new Promise<void>((resolve) => site.listen(0, '127.0.0.1', resolve));
    const { port } = site.address() as AddressInfo;
    const close = () => {
      access.cut();
      site.close();
      site.closeAllConnections();
    };
    const access = new Access(`http://127.0.0.1:${port}`, close);
    return access;
  }

  /** Ends the connections that are open. */
  cut(): void {
    for (const page of this.open) page.destroy();
    this.open.clear();
  }
}

/** What the page asks for goes out only after `wait`, one after another. The page has to be loaded after this. */
export async function slow(page: Page, wait: () => Promise<void>): Promise<void> {
  await page.routeWebSocket(/\/api\/v1\/ws$/, (socket) => {
    const server = socket.connectToServer();
    socket.onMessage((message) => void wait().then(() => server.send(message)));
  });
  await page.route('**/api/v1/**', async (route) => {
    await wait();
    await route.continue();
  });
  await page.reload();
}

/** What `vswitcher-live` does on a strih: gives a picture that it has encoded, always the same one here. */
export class Card {
  private readonly open = new Set<Socket>();
  /** One for the whole picture and one for that in fewer bits, which a page gets when its line or its computer is slow. */
  private readonly servers: Server[];

  private constructor(private readonly picture: Buffer, gives: boolean) {
    const serve = (socket: Socket) => {
      this.open.add(socket);
      let number = 0n;
      const send = () => gives && socket.write(this.message((number += 1n)));
      const again = setInterval(send, 1000 / 30);
      // It has nothing to answer.
      socket.on('data', () => {});
      socket.on('error', () => {});
      socket.on('close', () => {
        clearInterval(again);
        this.open.delete(socket);
      });
      if (!gives) return;
      const live = Buffer.from([2, 1, LIVE]);
      socket.write(Buffer.concat([length(live), live]));
    };
    this.servers = [createServer(serve), createServer(serve)];
  }

  static async at(folder: string, picture: string, gives = true): Promise<Card> {
    const card = new Card(await readFile(path.join(import.meta.dirname, 'live-picture.h264')), gives);
    for (const [n, name] of [`${picture}.sock`, `${picture}-small.sock`].entries()) {
      await new Promise<void>((resolve) => card.servers[n]!.listen(path.join(folder, name), resolve));
    }
    return card;
  }

  /** How many connections take it: some while a page watches. */
  get takers(): number {
    return this.open.size;
  }

  close(): void {
    for (const server of this.servers) server.close();
    for (const socket of this.open) socket.destroy();
  }

  /** As in `message.rs` of wstack-view. */
  private message(number: bigint): Buffer {
    const head = Buffer.alloc(32);
    const now = BigInt(Date.now()) * 1_000_000n;
    head.set([1, 1, 1, 1]);
    head.writeUInt16LE(1280, 4);
    head.writeUInt16LE(720, 6);
    head.writeBigUInt64LE(number, 8);
    head.writeBigInt64LE(now, 16);
    head.writeBigInt64LE(now, 24);
    const whole = Buffer.concat([head, this.picture]);
    return Buffer.concat([length(whole), whole]);
  }
}

const LIVE = 5;

function length(message: Buffer): Buffer {
  const length = Buffer.alloc(4);
  length.writeUInt32LE(message.length);
  return length;
}

/** This many milliseconds. */
export const pause = (ms: number) => new Promise<void>((resolve) => setTimeout(resolve, ms));

const program = path.resolve(import.meta.dirname, process.env.VSWITCHER_SIM ?? '../target/debug/vswitcher-sim');

type Press = (what: Locator) => Promise<void>;

export const test = base.extend<{ givesPicture: boolean; vswitcher: Vswitcher; page: Page; press: Press; network: Network; access: Access }>({
  /** With a finger where the device has a touch screen, else with the mouse. */
  press: async ({ hasTouch }, use) => use((what) => (hasTouch ? what.tap() : what.click())),

  /** Whether there are live pictures. Their program is `vswitcher.card`, and it does not run yet. */
  givesPicture: [false, { option: true }],

  vswitcher: async ({ givesPicture }, use) => {
    // On the strih it runs already (rig.config.ts).
    if (process.env.VSWITCHER_AT) return use(new Vswitcher(process.env.VSWITCHER_AT, ''));
    const folder = await mkdtemp(path.join(tmpdir(), 'vswitcher-e2e-'));
    const store = path.join(folder, 'vswitcher.json');
    const args = ['--listen', '127.0.0.1:0', '--box', 'strih-test', '--store', store];
    if (givesPicture) args.push('--multiview', path.join(folder, 'multiview.sock'));
    const child = spawn(program, args, { env: { ...process.env, RUST_LOG: 'info' }, stdio: ['ignore', 'pipe', 'inherit'] });
    const address = await new Promise<string>((resolve, reject) => {
      child.on('error', reject);
      child.on('exit', (code) => reject(new Error(`the simulator ended with ${code}`)));
      createInterface(child.stdout).on('line', (line) => {
        const found = /listening at (http:\S+)/.exec(line);
        if (found?.[1]) resolve(found[1]);
      });
    });
    await use(new Vswitcher(address, folder));
    child.removeAllListeners('exit');
    const ended = new Promise((resolve) => child.on('exit', resolve));
    child.kill();
    await ended;
    await rm(folder, { recursive: true });
  },

  network: async ({ vswitcher }, use) => {
    const network = await Network.to(vswitcher);
    await use(network);
    network.close();
  },

  access: async ({ vswitcher }, use) => {
    const access = await Access.to(vswitcher);
    await use(access);
    access.close();
  },

  /** The page is open, and at the end of the test its console has to be empty. */
  page: async ({ page, vswitcher }, use) => {
    const said: string[] = [];
    page.on('console', (message) => {
      if (['error', 'warning'].includes(message.type())) said.push(`${message.type()}: ${message.text()}`);
    });
    page.on('pageerror', (error) => said.push(`broken: ${error.message}`));
    await page.goto(vswitcher.address);
    await expect(page.locator('#version')).toHaveText(/^v\d+\.\d+\.\d+$/);
    await use(page);
    expect(said).toEqual([]);
  },
});

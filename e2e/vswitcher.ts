import { spawn } from 'node:child_process';
import { mkdtemp, rm } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import path from 'node:path';
import { createInterface } from 'node:readline';
import { test as base, expect, type Locator, type Page } from '@playwright/test';

export { expect };

/** The simulator: the real server and the real mixing logic, with pretended cameras. */
export class Vswitcher {
  constructor(readonly address: string) {}

  async state() {
    const answer = await fetch(`${this.address}/api/v1/state`);
    return await answer.json();
  }

  /** What another client does meanwhile. */
  async command(name: string, body: object): Promise<void> {
    await this.ask('POST', `/api/v1/${name}`, body);
  }

  async signal(source: string, signal: 'ok' | 'late' | 'lost' | 'off'): Promise<void> {
    await this.ask('PUT', `/sim/sources/${source}/signal`, { signal });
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

const program = path.resolve(import.meta.dirname, process.env.VSWITCHER_SIM ?? '../target/debug/vswitcher-sim');

type Press = (what: Locator) => Promise<void>;

export const test = base.extend<{ vswitcher: Vswitcher; page: Page; press: Press }>({
  /** With a finger where the device has a touch screen, else with the mouse. */
  press: async ({ hasTouch }, use) => use((what) => (hasTouch ? what.tap() : what.click())),

  vswitcher: async ({}, use) => {
    const folder = await mkdtemp(path.join(tmpdir(), 'vswitcher-e2e-'));
    const store = path.join(folder, 'vswitcher.json');
    const args = ['--listen', '127.0.0.1:0', '--box', 'strih-test', '--store', store];
    const child = spawn(program, args, { env: { ...process.env, RUST_LOG: 'info' }, stdio: ['ignore', 'pipe', 'inherit'] });
    const address = await new Promise<string>((resolve, reject) => {
      child.on('error', reject);
      child.on('exit', (code) => reject(new Error(`the simulator ended with ${code}`)));
      createInterface(child.stdout).on('line', (line) => {
        const found = /listening at (http:\S+)/.exec(line);
        if (found?.[1]) resolve(found[1]);
      });
    });
    await use(new Vswitcher(address));
    child.removeAllListeners('exit');
    const ended = new Promise((resolve) => child.on('exit', resolve));
    child.kill();
    await ended;
    await rm(folder, { recursive: true });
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

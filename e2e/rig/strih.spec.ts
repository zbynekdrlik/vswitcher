import type { Locator } from '@playwright/test';

import { expect, test } from '../vswitcher.ts';

type Source = { id: string; name: string; kind: string; signal: string };

/** Waits until this many different pictures were seen in it. The noise of real cameras makes every picture another one. */
const moves = async (picture: Locator, wanted = 20) => {
  const [different, seconds] = await picture.locator('canvas').evaluate(async (canvas: HTMLCanvasElement, wanted) => {
    const copy = new OffscreenCanvas(320, 180).getContext('2d', { willReadFrequently: true })!;
    const seen = new Set<number>();
    const begin = performance.now();
    while (seen.size < wanted && performance.now() < begin + 10_000) {
      await new Promise(requestAnimationFrame);
      copy.drawImage(canvas, 0, 0, 320, 180);
      const pixels = new Uint32Array(copy.getImageData(0, 0, 320, 180).data.buffer);
      seen.add(pixels.reduce((sum, pixel) => (sum * 31 + pixel) | 0, 0));
    }
    return [seen.size, (performance.now() - begin) / 1000] as const;
  }, wanted);
  expect(different).toBe(wanted);
  // For a moment it is not known, when the page got another stream. A decoder that is behind leaves pictures out, so none
  // waits for long; at four pictures a second that is 3.5 s, as in the tests of wstack-view.
  let delay = 0;
  await expect.poll(async () => (delay = Number(await picture.getAttribute('data-delay-ms')))).toBeGreaterThan(0);
  console.log(`${different} pictures were seen in ${seconds.toFixed(1)} s, ${delay} ms old`);
  expect(delay).toBeLessThan(3500);
};

test('the page cuts the real cameras', async ({ page, vswitcher, press }) => {
  const sources: Source[] = (await vswitcher.state()).sources;
  const cameras = sources.filter((one) => one.kind === 'camera' && one.signal === 'ok');
  expect(cameras.length).toBeGreaterThan(1);
  const cut = page.getByRole('button', { name: 'Cut', exact: true });
  for (const camera of cameras) {
    await press(page.getByRole('button', { name: camera.name, exact: true }));
    await expect(page.getByLabel('Náhľad', { exact: true })).toContainText(camera.name);
    await press(cut);
    await expect(page.getByLabel('Program', { exact: true })).toContainText(camera.name);
    await expect.poll(async () => (await vswitcher.state()).tally.program).toEqual([camera.id]);
  }
});

test('the page fades to Moderatori and lays CG over the program', async ({ page, vswitcher, press }) => {
  await press(page.getByRole('button', { name: 'Moderatori', exact: true }));
  await expect(page.getByLabel('Náhľad', { exact: true })).toContainText('Moderatori');
  await press(page.getByRole('button', { name: 'Fade', exact: true }));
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
  // What vswitcher says about itself is a page that every strih has. The strih opens it, so this is its own address: the one
  // from here may lead to it only from here, as in Poprad.
  await page.getByLabel('Adresa stránky').fill('http://127.0.0.1:8780/api/status');
  await page.getByLabel('Adresa stránky').press('Enter');
  const find = async (name: string): Promise<Source | undefined> =>
    (await state()).sources.find((one: Source) => one.name === name);
  await expect.poll(async () => (await find('Nová stránka'))?.signal, { timeout: 20_000 }).toBe('ok');

  await press(page.getByRole('link', { name: 'Ovládanie' }));
  await press(page.getByRole('button', { name: 'Nová scéna', exact: true }));
  await press(page.getByRole('button', { name: 'Cut', exact: true }));
  await expect(page.getByLabel('Program', { exact: true })).toContainText('Nová scéna');
  await expect.poll(async () => (await state()).tally.program).toContain(camera.id);
  // Twice away from it, so it is in the preview no more.
  for (const name of [camera.name, 'Moderatori']) {
    await press(page.getByRole('button', { name, exact: true }));
    await press(page.getByRole('button', { name: 'Cut', exact: true }));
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

/** Browsers decode only on https:// or on their own computer, so the page goes through `network`, which is here. */
test('the sound of the program is there to hear', async ({ page, network, browserName }) => {
  await page.goto(network.address);
  const { packets, words, form, loudest } = await page.evaluate(async () => {
    const program = new WebSocket(`${location.origin.replace('http', 'ws')}/api/v1/listen/program`);
    program.binaryType = 'arraybuffer';
    const words: string[] = [];
    let packets = 0;
    let loudest = 0;
    const form = new Set<string>();
    const decoder = new AudioDecoder({
      output: (sound) => {
        form.add(`${sound.sampleRate} Hz, ${sound.numberOfChannels} sides`);
        const side = new Float32Array(sound.numberOfFrames);
        for (let planeIndex = 0; planeIndex < sound.numberOfChannels; planeIndex += 1) {
          sound.copyTo(side, { planeIndex, format: 'f32-planar' });
          loudest = side.reduce((most, x) => Math.max(most, Math.abs(x)), loudest);
        }
        sound.close();
      },
      error: (why) => console.log(`the sound is not decoded: ${why}`),
    });
    const opus = { codec: 'opus', sampleRate: 48_000, numberOfChannels: 2 };
    decoder.configure(opus);
    const first = new Promise<void>((come, never) => {
      program.onmessage = ({ data }) => {
        if (typeof data === 'string') return void words.push(data);
        if (decoder.state === 'configured') decoder.decode(new EncodedAudioChunk({ type: 'key', timestamp: packets * 20_000, data }));
        packets += 1;
        come();
      };
      setTimeout(() => never(new Error(`no sound in 10 s, only: ${words}`)), 10_000);
    });
    await first;
    await new Promise((resolve) => setTimeout(resolve, 4000));
    program.close();
    if (decoder.state === 'configured') await decoder.flush();
    return { packets, words: words.filter(Boolean), form: [...form], loudest };
  });
  // How loud it is depends on who plays there just now.
  const level = loudest > 0 ? `${(20 * Math.log10(loudest)).toFixed(1)} dB at most` : 'all of it silent';
  console.log(`${packets} packets of sound came in 4 s, ${form.length > 0 ? level : 'not decoded here'}`);
  expect(words).toEqual([]);
  // The WebKit of Playwright says that it decodes Opus and gives up at the first packet, so there they are only counted.
  expect(form).toEqual(browserName === 'webkit' ? [] : ['48000 Hz, 2 sides']);
  expect(loudest).toBeLessThan(1.5);
  // Fifty a second.
  expect(packets).toBeGreaterThan(180);
  expect(packets).toBeLessThan(220);
});

/** Browsers decode only on https:// or on their own computer, so the page goes through `network`, which is here. */
test('the live multiview is seen and moves, a click in it is preview and a double click program', async ({ page, network, vswitcher, press }) => {
  await page.goto(network.address);
  const multiview = page.getByRole('region', { name: 'Multiview' });
  await expect(multiview).toHaveClass(/live/, { timeout: 15_000 });
  const canvas = multiview.locator('canvas');
  const { views, sources } = await vswitcher.state();
  const size = await canvas.evaluate((canvas: HTMLCanvasElement) => [canvas.width, canvas.height]);
  expect(size).toEqual([views.multiview.width, views.multiview.height]);
  // How many pictures this computer shows says nothing of the strih: it has no decoder but its processor, and of 60 in
  // 2 s it managed 11 to 31, also of a stream made here. `rig_release.py` counts what the strih gives.
  await moves(multiview);
  const field = (camera: Source) => multiview.getByRole('button', { name: `Obraz ${camera.name}`, exact: true });
  const cameras: Source[] = sources.filter((one: Source) => one.kind === 'camera' && one.signal === 'ok');
  const { program, preview } = await vswitcher.state();
  // Not one that is in the preview already: it would be there without the click too.
  const first = cameras.find((one) => ![program, preview].includes(one.id));
  const second = cameras.find((one) => ![program, first!.id].includes(one.id));
  await press(field(first!));
  await expect.poll(async () => (await vswitcher.state()).preview).toBe(first!.id);
  expect((await vswitcher.state()).program).toBe(program);
  await field(second!).dblclick();
  await expect.poll(async () => (await vswitcher.state()).program).toBe(second!.id);
});

test('each camera is seen large and moves, and nothing there cuts', async ({ page, network, vswitcher, press }) => {
  const { sources, program, preview } = await vswitcher.state();
  const cameras: Source[] = sources.filter((one: Source) => one.kind === 'camera' && one.signal === 'ok');
  // The box of a camera that is switched off sends a picture that stands still.
  const standing = (await vswitcher.cameras()).filter((one) => one.hasSignal === false).map((one) => one.camera);
  const moving = cameras.filter((one) => !standing.includes(one.id));
  expect(moving.length, `all cameras are off: ${standing}`).toBeGreaterThan(0);
  await page.goto(`${network.address}/#kamera/${cameras[0]!.id}`);
  for (const camera of cameras) {
    await press(page.getByRole('navigation', { name: 'Kamery' }).getByRole('link', { name: camera.name, exact: true }));
    const large = page.getByRole('region', { name: camera.name, exact: true });
    await expect(large, camera.name).toHaveClass(/live/, { timeout: 15_000 });
    const size = await large.locator('canvas').evaluate((canvas: HTMLCanvasElement) => [canvas.width, canvas.height]);
    expect(size, camera.name).toEqual([1920, 1080]);
    if (moving.includes(camera)) await moves(large);
    await press(large);
    await large.dblclick();
  }
  const after = await vswitcher.state();
  expect([after.program, after.preview]).toEqual([program, preview]);
});

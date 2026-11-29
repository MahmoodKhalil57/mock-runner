/// <reference types="node" />
import { readFileSync, writeFileSync, existsSync, mkdirSync } from "node:fs";
import path from "node:path";
import { pathToFileURL } from "node:url";
import { PNG } from "pngjs";
import { chromium } from "playwright";

const [origin, base, renders, out, ...ids] = process.argv.slice(2);
if (!origin || !base || !renders || !out || !ids.length) {
  console.error("usage: parity.ts <origin> <base> <renders dir> <out dir> <route@WxH>...");
  process.exit(1);
}
mkdirSync(out, { recursive: true });

const TOLERANCE = 24;
type Image = { width: number; height: number; data: Buffer };

const decode = (source: string | Buffer): Image =>
  PNG.sync.read(typeof source === "string" ? readFileSync(source) : source);

function score(a: Image, b: Image) {
  let off = 0;
  const heat = Buffer.alloc(a.width * a.height * 4);
  for (let i = 0; i < a.width * a.height; i++) {
    const p = i * 4;
    const d = Math.max(
      Math.abs(a.data[p]! - (b.data[p] ?? 0)),
      Math.abs(a.data[p + 1]! - (b.data[p + 1] ?? 0)),
      Math.abs(a.data[p + 2]! - (b.data[p + 2] ?? 0)),
    );
    const bad = d > TOLERANCE;
    if (bad) off++;
    heat[p] = bad ? 255 : a.data[p]! / 4;
    heat[p + 1] = bad ? 40 : a.data[p + 1]! / 4;
    heat[p + 2] = bad ? 40 : a.data[p + 2]! / 4;
    heat[p + 3] = 255;
  }
  return { off: off / (a.width * a.height), heat };
}

function sideBySide(images: Buffer[], width: number, height: number) {
  const gap = 8;
  const png = new PNG({ width: images.length * (width + gap) - gap, height });
  png.data.fill(0);
  images.forEach((img, k) => {
    for (let y = 0; y < height; y++)
      img.copy(png.data, (y * png.width + k * (width + gap)) * 4, y * width * 4, (y + 1) * width * 4);
  });
  return PNG.sync.write(png);
}

const parse = (spec: string) => {
  const [route = "/", size = "1080x640"] = spec.split("@");
  const [width, height] = size.split("x").map(Number) as [number, number];
  return { id: `extra-${route.replace(/[^a-z0-9]+/gi, "-")}-${size}`, route, width, height };
};

const browser = await chromium.launch({ headless: true });
const results: string[] = [];
for (const spec of ids) {
  const { id, route, width, height } = parse(spec);
  const blitzFile = path.join(renders, `${id}.png`);
  const dumpFile = path.join(renders, `${id}.html`);
  if (!existsSync(blitzFile) || !existsSync(dumpFile)) {
    results.push(`${id}: no Blitz render or snapshot in ${renders}`);
    continue;
  }
  const context = await browser.newContext({
    viewport: { width, height },
    colorScheme: "dark",
    reducedMotion: "reduce",
  });
  const page = await context.newPage();
  await page.goto(`${origin}${base}${route.replace(/^\//, "")}`, { waitUntil: "load" });
  await page.waitForFunction(
    () =>
      !!document.querySelector("ui-app-shell header") &&
      !document.querySelector("ui-frame[settling], [aria-busy='true'], ui-loading, ui-skeleton"),
    undefined,
    { timeout: 60_000, polling: 250 },
  );
  await page.evaluate(() => document.fonts.ready);
  await page.waitForTimeout(1500);
  const real = decode(await page.screenshot());
  await page.goto(pathToFileURL(dumpFile).href, { waitUntil: "load" });
  const snapshot = decode(await page.screenshot());
  await context.close();
  const blitz = decode(blitzFile);
  const composer = score(real, snapshot);
  const painter = score(snapshot, blitz);
  const total = score(real, blitz);
  writeFileSync(
    path.join(out, `${id}.png`),
    sideBySide([real.data, snapshot.data, blitz.data, total.heat], width, height),
  );
  results.push(
    `${id}: real vs Blitz ${(total.off * 100).toFixed(1)}% · real vs snapshot in Chrome ${(composer.off * 100).toFixed(1)}% · snapshot in Chrome vs Blitz ${(painter.off * 100).toFixed(1)}%`,
  );
}
await browser.close();
console.log(results.join("\n"));

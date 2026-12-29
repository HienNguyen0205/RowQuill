import { spawn } from 'node:child_process';
import { mkdtemp, readFile, realpath, rm } from 'node:fs/promises';
import { createServer } from 'node:net';
import { tmpdir } from 'node:os';
import { basename, dirname, join } from 'node:path';
import { DatabaseSync } from 'node:sqlite';
import { randomUUID } from 'node:crypto';
import { setTimeout as sleep } from 'node:timers/promises';
import { chromium } from '@playwright/test';

const [executable, fixtureUrl, fixtureCa, count, profileMode = 'persistent', workspaceSchema = '2'] = process.argv.slice(2);
const fixture = new URL(fixtureUrl);
if (fixture.protocol !== 'postgres:' || fixture.password || !['localhost', '127.0.0.1'].includes(fixture.hostname)) {
  throw new Error('The benchmark expects a passwordless disposable PostgreSQL fixture on loopback.');
}
const migrationFiles = ['001_init.sql', '002_workspace.sql'];
if (workspaceSchema === '3') migrationFiles.push('003_productivity.sql');
const migrations = await Promise.all(migrationFiles.map(name =>
  readFile(new URL(`../src-tauri/migrations/${name}`, import.meta.url), 'utf8')));
const profile = { id: randomUUID(), label: 'Benchmark PostgreSQL', host: fixture.hostname, port: Number(fixture.port || 5432), database: decodeURIComponent(fixture.pathname.slice(1)), user: decodeURIComponent(fixture.username), environment: 'local', saveHistory: false, tls: { mode: 'verifyFull', caPem: await readFile(fixtureCa, 'utf8') } };
const sql = await readFile(new URL('../tests/fixtures/postgres/large-result.sql', import.meta.url), 'utf8');
const thresholdsMs = { startup: 2500, firstRow: 300, scrolling: 25 };
const samples = [];
const temporaryRoot = await realpath(tmpdir());

async function freePort() {
  const server = createServer();
  await new Promise((resolve, reject) => server.once('error', reject).listen(0, '127.0.0.1', resolve));
  const { port } = server.address();
  await new Promise((resolve, reject) => server.close(error => error ? reject(error) : resolve()));
  return port;
}

async function connect(port, processState) {
  const url = `http://127.0.0.1:${port}`;
  for (let attempt = 0; attempt < 125; attempt++) {
    if (processState.exitCode !== null) throw new Error(`Rowquill exited before the WebView started (${processState.exitCode})`);
    try { if ((await fetch(`${url}/json/version`, { signal: AbortSignal.timeout(400) })).ok) return await chromium.connectOverCDP(url, { timeout: 4000 }); }
    catch { /* The WebView is still starting. */ }
    await sleep(100);
  }
  throw new Error('Could not attach to the Rowquill benchmark WebView');
}

async function waitForWebviewExit(port) {
  const endpoint = `http://127.0.0.1:${port}/json/version`;
  for (let attempt = 0; attempt < 20; attempt++) {
    await sleep(150);
    if (!(await fetch(endpoint, { signal: AbortSignal.timeout(350) }).catch(() => null))) return;
  }
  throw new Error(`The previous benchmark WebView is still listening on port ${port}`);
}

function p95(values) {
  const sorted = [...values].sort((a, b) => a - b);
  return Math.round(sorted[Math.ceil(sorted.length * 0.95) - 1] * 10) / 10;
}

async function runIteration(benchmarkRoot) {
  const workspace = await mkdtemp(join(benchmarkRoot, 'run-'));
  const database = new DatabaseSync(join(workspace, 'workspace.sqlite'));
  try {
    for (const migration of migrations) database.exec(migration);
    database.prepare('INSERT INTO profiles (id, label, profile_json) VALUES (?, ?, ?)').run(profile.id, profile.label, JSON.stringify(profile));
  } finally {
    database.close();
  }
  const webviewProfile = join(profileMode === 'fresh' ? workspace : benchmarkRoot, 'webview');
  const port = await freePort();
  const launch = Date.now();
  const app = spawn(executable, [], { windowsHide: true, stdio: 'inherit', env: {
    ...process.env, ROWQUILL_ACCEPTANCE_WORKSPACE: workspace, WEBVIEW2_USER_DATA_FOLDER: webviewProfile,
    WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS: `--remote-debugging-address=127.0.0.1 --remote-debugging-port=${port}`,
  } });
  let browser;
  try {
    browser = await connect(port, app);
    const context = browser.contexts()[0];
    const page = context.pages()[0] ?? await context.waitForEvent('page', { timeout: 15000 });
    await page.waitForFunction(() => performance.getEntriesByName('rowquill.editorReady').length > 0);
    const startupTiming = await page.evaluate(start => ({
      hostToNavigation: performance.timeOrigin - start,
      navigationToEditor: performance.getEntriesByName('rowquill.editorReady')[0].startTime,
    }), launch);
    const startup = startupTiming.hostToNavigation + startupTiming.navigationToEditor;
    const select = page.getByRole('combobox', { name: 'Console connection' });
    await page.keyboard.press('Control+t');
    await select.selectOption(profile.id);
    const editor = page.getByRole('textbox', { name: 'SQL editor input' });
    await editor.press('Control+a');
    await page.keyboard.insertText(sql);
    await page.evaluate(() => {
      performance.clearMarks('rowquill.firstRowPaint');
      performance.clearMarks('rowquill.firstRowReadable');
    });
    await editor.press('Control+Enter');
    await page.waitForFunction(() => performance.getEntriesByName('rowquill.firstRowPaint').length > 0);
    const paint = await page.evaluate(() => performance.getEntriesByName('rowquill.firstRowPaint')[0].detail);
    await page.getByText('10,000 shown · 10,000 loaded · Truncated').waitFor();
    const frames = await page.getByRole('grid', { name: 'Query result grid' }).evaluate(async element => {
      const samples = [];
      let previous = performance.now();
      for (let frame = 0; frame < 90; frame++) {
        element.scrollTop += 140;
        const now = await new Promise(resolve => requestAnimationFrame(resolve));
        if (frame > 2) samples.push(now - previous);
        previous = now;
      }
      return samples;
    });
    const firstRowReadable = await page.evaluate(runId => performance.getEntriesByName('rowquill.firstRowReadable')
      .find(entry => entry.detail.runId === runId)?.detail.elapsedMs, paint.runId);
    if (!Number.isFinite(firstRowReadable)) throw new Error('Missing firstRowReadable measurement for the benchmark query.');
    return { startup, startupTiming, firstRow: paint.elapsedMs, firstRowReadable, frames };
  } finally {
    app.kill();
    await browser?.close().catch(() => {});
    await waitForWebviewExit(port);
  }
}

const benchmarkRoot = await mkdtemp(join(temporaryRoot, 'rowquill-benchmark-'));
try {
  for (let iteration = 0; iteration < Number(count); iteration++) {
    samples.push(await runIteration(benchmarkRoot));
  }
} finally {
  const target = await realpath(benchmarkRoot);
  if (dirname(target) === temporaryRoot && basename(target).startsWith('rowquill-benchmark-')) {
    await rm(target, { recursive: true, force: true, maxRetries: 5, retryDelay: 200 }).catch(error => console.warn(`Could not remove test workspace ${target}: ${error.code}`));
  }
}

const metrics = {
  startup: p95(samples.map(sample => sample.startup)),
  firstRow: p95(samples.map(sample => sample.firstRow)),
  firstRowReadable: p95(samples.map(sample => sample.firstRowReadable)),
  scrolling: p95(samples.flatMap(sample => sample.frames)),
};
const passed = samples.length >= 20 && Object.keys(thresholdsMs).every(metric => metrics[metric] <= thresholdsMs[metric]);
console.log(JSON.stringify({ configuration: { webviewProfile: profileMode, workspaceSchema: Number(workspaceSchema), newProcessPerSample: true }, p95Ms: metrics, thresholdsMs, passed, samples }, null, 2));
if (!passed) process.exitCode = 1;

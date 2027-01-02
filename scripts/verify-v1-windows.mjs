import assert from 'node:assert/strict';
import { execFile, spawn } from 'node:child_process';
import { once } from 'node:events';
import { mkdtemp, readFile, realpath, rm } from 'node:fs/promises';
import { createServer } from 'node:net';
import { tmpdir } from 'node:os';
import { basename, dirname, join } from 'node:path';
import { DatabaseSync } from 'node:sqlite';
import { setTimeout as sleep } from 'node:timers/promises';
import { fileURLToPath } from 'node:url';
import { promisify } from 'node:util';
import { chromium, expect } from '@playwright/test';

const [executable, fixtureUrl, ca, psql, disposable, csvPicker] = process.argv.slice(2);
const fixture = new URL(fixtureUrl);
if (disposable !== '--disposable' || fixture.protocol !== 'postgres:' || fixture.password || fixture.search || fixture.hash || fixture.hostname !== 'localhost') {
  throw new Error('Use a passwordless disposable PostgreSQL fixture on localhost with --disposable.');
}
if (csvPicker && csvPicker !== '--csv-picker') throw new Error(`Unexpected option: ${csvPicker}`);
const runFile = promisify(execFile);
const powershell = join(process.env.SystemRoot, 'System32', 'WindowsPowerShell', 'v1.0', 'powershell.exe');
const temporaryRoot = await realpath(tmpdir());
const root = await mkdtemp(join(temporaryRoot, 'rowquill-v1-smoke-'));
const profileId = '3e552251-ce04-4e59-a269-8df8660d9641';
const profile = { id: profileId, label: 'Acceptance PostgreSQL', host: 'localhost', port: Number(fixture.port || 5432),
  database: decodeURIComponent(fixture.pathname.slice(1)), user: decodeURIComponent(fixture.username), tls: { mode: 'verifyFull', caPem: await readFile(ca, 'utf8') }, environment: 'local', saveHistory: false };
const draft = 'SELECT 17 AS restored_mvp_draft;';
const checks = [];
let app, browser;

function passed(check) {
  checks.push(check);
  console.log(check);
}

async function sql(text) {
  const { stdout } = await runFile(psql, ['-X', '-v', 'ON_ERROR_STOP=1', '--dbname', fixtureUrl, '--no-align', '--tuples-only', '--quiet', '--command', text]);
  return stdout.trim();
}

async function start() {
  const listener = createServer();
  listener.listen(0, '127.0.0.1');
  await once(listener, 'listening');
  const port = listener.address().port;
  await new Promise((resolve, reject) => listener.close(error => error ? reject(error) : resolve()));
  const endpoint = `http://127.0.0.1:${port}`;
  app = spawn(executable, [], { windowsHide: true, env: {
    ...process.env, ROWQUILL_ACCEPTANCE_WORKSPACE: root, WEBVIEW2_USER_DATA_FOLDER: join(root, 'webview'),
    WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS: `--remote-debugging-address=127.0.0.1 --remote-debugging-port=${port}`,
  } });
  for (let attempt = 0; attempt < 150; attempt++) {
    const reply = await fetch(`${endpoint}/json/version`, { signal: AbortSignal.timeout(300) }).catch(() => null);
    if (reply?.ok) break;
    assert.equal(app.exitCode, null);
    await sleep(100);
  }
  browser = await chromium.connectOverCDP(endpoint, { timeout: 6000 });
  const context = browser.contexts()[0];
  const page = context.pages()[0] ?? await context.waitForEvent('page', { timeout: 15000 });
  page.setDefaultTimeout(10000);
  await expect(page.getByRole('textbox', { name: 'SQL editor input' })).toBeVisible({ timeout: 15000 });
  return page;
}

async function invoke(page, cmd, args = {}) {
  return page.evaluate(async ({ cmd, args }) => {
    try { return await window.__TAURI_INTERNALS__.invoke(cmd, args); }
    catch (error) { throw new Error(error?.message ?? String(error)); }
  }, { cmd, args });
}

async function editSql(page, text) {
  const editor = page.getByRole('textbox', { name: 'SQL editor input' });
  await editor.press('Control+a');
  await page.keyboard.insertText(text);
  return editor;
}

async function runSql(page, text, shortcut = 'Control+Enter') {
  const editor = await editSql(page, text);
  await editor.press(shortcut);
}

try {
  const database = new DatabaseSync(join(root, 'workspace.sqlite'));
  const tabId = '4bcdcd0b-69d6-4d16-9a67-496c7aecb51a';
  try {
    for (const migration of ['001_init.sql', '002_workspace.sql']) {
      database.exec(await readFile(new URL(`../src-tauri/migrations/${migration}`, import.meta.url), 'utf8'));
    }
    database.prepare('INSERT INTO profiles (id,label,profile_json) VALUES (?,?,?)').run(profileId, profile.label, JSON.stringify(profile));
    database.prepare('INSERT INTO query_history (connection_id,connection_label,sql,started_at) VALUES (?,?,?,?)').run(profileId, profile.label, 'SELECT 18 AS migrated_history', Date.now());
    database.prepare('INSERT INTO workspace (singleton,snapshot) VALUES (1,?)').run(JSON.stringify({ activeId: tabId, tabs: [
      { id: tabId, title: 'MVP draft', connectionId: profileId, text: draft, savedText: '', selection: { anchorUtf16: 0, focusUtf16: 0 }, eol: '\n' },
    ], layout: { explorerWidth: 284, resultsHeight: 265, explorerHidden: false, theme: 'dark', density: 'normal' } }));
  } finally { database.close(); }
  await runFile(psql, ['-X', '-v', 'ON_ERROR_STOP=1', '--dbname', fixtureUrl, '--file',
    fileURLToPath(new URL('../tests/fixtures/postgres/acceptance.sql', import.meta.url))], { env: { ...process.env, PGCLIENTENCODING: 'UTF8' } });

  let page = await start();
  assert.equal((await invoke(page, 'app_info')).version, '1.0.0');
  const editorRegion = page.getByRole('region', { name: 'SQL editor' });
  await expect(editorRegion).toContainText('restored_mvp_draft');
  await expect(page.getByRole('separator', { name: 'Connections width' })).toHaveAttribute('aria-valuenow', '284');
  await page.keyboard.press('Control+Alt+h');
  await expect(page.getByRole('dialog', { name: 'Query history' })).toContainText('migrated_history');
  await page.keyboard.press('Escape');
  passed('A5: v2 MVP profile, unsaved SQL, pane width and history restored');

  const tls = value => invoke(page, 'test_connection', { profile: value });
  const server = await tls(profile);
  assert.equal(server.database, fixture.pathname.slice(1));
  await assert.rejects(tls({ ...profile, host: '127.0.0.1' }), /TLS verification failed/);
  await assert.rejects(tls({ ...profile, tls: { mode: 'verifyFull' } }), /TLS verification failed/);
  passed('A1: correct CA and hostname accepted; wrong hostname and untrusted chain rejected by desktop IPC');

  const object = page.getByRole('treeitem', { name: 'Acceptance PostgreSQL' });
  await object.press('ArrowRight');
  await page.getByRole('treeitem', { name: 'rowquill_demo' }).press('ArrowRight');
  await page.getByRole('treeitem', { name: 'order_lines', exact: true }).press('Enter');
  const table = page.getByRole('grid', { name: 'Table data grid' });
  await expect(table.getByRole('gridcell', { name: 'First line' })).toBeVisible();
  await table.press('ArrowRight'); await table.press('ArrowRight');
  async function stageNote(value) {
    await table.press('F2');
    await page.getByRole('textbox', { name: 'Value', exact: true }).fill(value);
    await page.getByRole('button', { name: 'Stage change' }).press('Enter');
  }
  await stageNote('First local change');
  await table.press('ArrowDown');
  await stageNote('Second local change');
  await sql("UPDATE rowquill_demo.order_lines SET note='Concurrent change' WHERE order_id=1 AND line_no=2");
  await page.getByRole('button', { name: 'Review 2 changes' }).press('Enter');
  const diff = page.getByRole('dialog', { name: 'Review table changes' });
  await diff.getByRole('button', { name: 'Apply transaction' }).press('Enter');
  await expect(diff.getByRole('alert')).toContainText('rolled back');
  await expect(diff).toContainText('First local change');
  await expect(diff).toContainText('Second local change');
  assert.equal(await sql("SELECT string_agg(note, ' | ' ORDER BY line_no) FROM rowquill_demo.order_lines WHERE order_id=1"), 'First line | Concurrent change');
  await diff.getByRole('button', { name: 'Discard all' }).press('Enter');
  passed('A7: keyboard staging and composite-key conflict kept both changes and rolled back the batch');

  await page.keyboard.press('Control+t');
  const results = page.getByRole('region', { name: 'Query results' });
  await runSql(page, 'SELECT 42 AS first; SELECT 1 / 0; INSERT INTO rowquill_demo.order_lines VALUES (1, 3, \'Skipped\');', 'Control+Shift+Enter');
  await expect(results.getByRole('alert')).toContainText('division by zero');
  await expect(results.getByRole('gridcell', { name: '42', exact: true })).toBeVisible();
  assert.equal(await sql('SELECT count(*) FROM rowquill_demo.order_lines WHERE order_id=1 AND line_no=3'), '0');
  const generation = await invoke(page, 'catalog_revision');
  const completion = 'WITH c AS (SELECT 1 AS native_column) SELECT x. FROM c x';
  const items = await invoke(page, 'complete_sql', { request: { text: completion, cursorUtf16: completion.indexOf(' FROM c'), connectionId: profileId, catalogGeneration: generation } });
  assert.ok(items.some(item => item.label === 'native_column'));
  await runSql(page, 'SELECT $$one;two$$ AS literal /* ; */;');
  await expect(results.getByRole('gridcell', { name: 'one;two', exact: true })).toBeVisible();
  const editor = await editSql(page, "SELECT 0;\nSELECT '😀', missing_column;");
  await editor.press('Home');
  await editor.press('Shift+End');
  await editor.press('Control+Enter');
  await expect(results.getByRole('alert')).toContainText('column "missing_column" does not exist');
  await expect(editorRegion.locator('.squiggly-error')).toBeVisible();
  await page.keyboard.insertText('/* marker */');
  await expect(editorRegion.locator('.view-lines')).toContainText('/* marker */missing_column');
  passed('A3: quoted semicolons, PostgreSQL error marker and caret mapping in a selected statement after an emoji');

  await editSql(page, 'SELECT 1;');
  await page.keyboard.press('Control+Shift+p');
  await page.getByRole('button', { name: 'Explain analyze statement' }).press('Enter');
  const analyze = page.getByRole('dialog', { name: 'Execute EXPLAIN ANALYZE?' });
  await expect(analyze.getByRole('button', { name: 'Execute with ANALYZE' })).toBeVisible();
  await analyze.getByRole('button', { name: 'Cancel', exact: true }).press('Enter');
  await expect(analyze).toBeHidden();
  passed('A8: script stop-on-error, retained result, CTE completion and EXPLAIN ANALYZE confirmation');

  await runSql(page, 'CREATE TEMP TABLE native_only_a AS SELECT 77 AS value;');
  await expect(results.getByText('Statement completed')).toBeVisible();
  await runSql(page, 'SELECT * FROM native_only_a;');
  await expect(results.getByRole('gridcell', { name: '77', exact: true })).toBeVisible();
  await page.keyboard.press('Control+t');
  await runSql(page, 'SELECT * FROM native_only_a;');
  await expect(results.getByRole('alert')).toContainText('does not exist');
  await page.getByRole('tab', { name: 'Console 2' }).click();
  const cancel = page.getByRole('button', { name: 'Cancel query' });
  await runSql(page, 'SELECT pg_sleep(45);');
  await expect(cancel).toBeEnabled();
  await page.getByRole('tab', { name: 'Console 3' }).click();
  await runSql(page, 'SELECT 203 AS other_console FROM pg_sleep(10);');
  await expect.poll(() => sql("SELECT count(*) FROM pg_catalog.pg_stat_activity WHERE query LIKE 'SELECT 203 AS other_console FROM pg_sleep(%' AND wait_event = 'PgSleep'"), { timeout: 15000 }).toBe('1');
  await page.getByRole('tab', { name: 'Console 2' }).click();
  await page.keyboard.press('Control+Shift+F2');
  await expect(results.getByText('Query cancelled')).toBeVisible({ timeout: 10000 });
  await page.getByRole('tab', { name: 'Console 3' }).click();
  await expect(results.getByRole('gridcell', { name: '203', exact: true })).toBeVisible({ timeout: 15000 });
  passed('A2: native consoles isolated their temp tables; one finished while the other was cancelled');

  await page.locator('summary[aria-label="Settings"]').click();
  await page.getByRole('combobox', { name: 'Interface language' }).selectOption('vi-VN');
  await page.keyboard.press('Control+Shift+p');
  const palette = page.getByRole('dialog', { name: 'Bảng lệnh' });
  const search = palette.getByRole('textbox', { name: 'Tìm lệnh' });
  await search.fill('chay toan bo');
  await expect(palette.getByRole('button', { name: /Chạy toàn bộ tập lệnh/ })).toBeVisible();
  await search.evaluate(element => element.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', isComposing: true, bubbles: true })));
  await expect(palette).toBeVisible();
  await page.keyboard.press('Escape');
  passed('A9: Vietnamese accent-insensitive palette and simulated composition in desktop WebView');

  const closed = once(app, 'exit', { signal: AbortSignal.timeout(15000) });
  const { stdout } = await runFile(powershell, ['-NoProfile', '-NonInteractive', '-Command', `(Get-Process -Id ${app.pid}).CloseMainWindow()`]);
  assert.equal(stdout.trim(), 'True');
  assert.equal((await closed)[0], 0);
  await browser.close().catch(() => {});
  page = await start();
  await expect(page.locator('html')).toHaveAttribute('lang', 'vi-VN');
  await page.getByRole('tab', { name: 'MVP draft' }).click();
  await expect(page.getByRole('region', { name: 'Trình soạn SQL' })).toContainText('restored_mvp_draft');
  passed('A5: native close and reopen preserved the migrated draft and Vietnamese setting');

  const verified = new DatabaseSync(join(root, 'workspace.sqlite'), { readOnly: true });
  try {
    assert.equal(verified.prepare('PRAGMA user_version').get().user_version, 8);
    assert.equal(verified.prepare('SELECT count(*) AS count FROM query_history').get().count, 1);
  } finally { verified.close(); }
  passed('A5: migrated SQLite schema is version 8 and opt-out kept history at one row');

  await page.locator('summary[aria-label="Cài đặt"]').click();
  await page.getByRole('combobox', { name: 'Ngôn ngữ giao diện' }).selectOption('en-US');
  await page.keyboard.press('Control+t');
  const largeSql = await readFile(new URL('../tests/fixtures/postgres/large-result.sql', import.meta.url), 'utf8');
  await runSql(page, largeSql);
  const queryGrid = page.getByRole('grid', { name: 'Query result grid' });
  const truncated = page.getByText('10,000 shown · 10,000 loaded · Truncated');
  await expect(truncated).toBeVisible({ timeout: 15000 });
  await queryGrid.press('Control+End');
  await expect(queryGrid.getByRole('rowheader', { name: '10000', exact: true })).toBeVisible();
  const largeTab = await page.getByRole('tablist', { name: 'SQL consoles' }).getByRole('tab', { selected: true }).getAttribute('id');
  await page.getByRole('tab', { name: 'MVP draft' }).click();
  await page.locator(`#${largeTab}`).click();
  await expect(truncated).toBeVisible();
  passed('A4: the 100,000-row result capped at 10,000, supported keyboard scrolling and survived a tab switch');

  await page.getByRole('tab', { name: 'MVP draft' }).click();
  await runSql(page, 'SELECT id, customer, total, NULL::text AS optional, note FROM rowquill_demo.orders ORDER BY id;');
  await expect(queryGrid.getByRole('gridcell', { name: '9223372036854775807', exact: true })).toBeVisible();
  await page.getByRole('textbox', { name: 'Filter loaded rows' }).fill('Sài Gòn');
  await expect(page.getByText('1 shown · 3 loaded')).toBeVisible();
  const columnsButton = page.getByRole('button', { name: 'Visible columns' });
  await columnsButton.press('Enter');
  await page.getByRole('checkbox', { name: 'total 3' }).uncheck();
  await columnsButton.press('Enter');
  const exportButton = page.getByRole('button', { name: 'Export results', exact: true });
  await expect(exportButton).toBeEnabled();
  await exportButton.press('Enter');
  const csvDialog = page.getByRole('dialog', { name: 'Export results' });
  await expect(csvDialog).toContainText('1 row shown · 4 columns');
  await csvDialog.getByRole('textbox', { name: 'NULL marker' }).fill('<null>');
  if (csvPicker) {
    const output = join(root, 'acceptance.csv');
    console.log(`Save the CSV to ${output} in the Windows picker.`);
    await csvDialog.getByRole('button', { name: 'Choose file…' }).press('Enter');
    await expect(page.getByText('1 row exported')).toBeVisible({ timeout: 120000 });
    const csv = await readFile(output, 'utf8');
    assert.match(csv, /^id,customer,optional,note\r?\n9223372036854775807,Sài Gòn,<null>,'=1\+1\r?\n$/u);
    passed('A4: native CSV preserved filtering, visible column order, bigint, custom NULL marker and formula neutralization');
  } else {
    await csvDialog.getByRole('button', { name: 'Cancel', exact: true }).press('Enter');
    await expect(csvDialog).toBeHidden();
    passed('A4: desktop export prepared one filtered row with four visible columns and a custom NULL marker');
  }
  console.log(JSON.stringify({ version: '1.0.0', postgres: server.serverVersion, checks }, null, 2));
} catch (error) {
  console.error(JSON.stringify({ completed: checks }, null, 2));
  throw error;
} finally {
  app?.kill();
  await browser?.close().catch(() => {});
  const target = await realpath(root);
  if (dirname(target) === temporaryRoot && basename(target).startsWith('rowquill-v1-smoke-')) {
    await rm(target, { recursive: true, force: true, maxRetries: 8, retryDelay: 200 });
  }
}

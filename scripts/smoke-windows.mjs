import { spawn } from 'node:child_process';
import { once } from 'node:events';
import { mkdtemp, rm } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { DatabaseSync } from 'node:sqlite';
import { setTimeout as sleep } from 'node:timers/promises';

const [executable] = process.argv.slice(2);
if (!executable) throw new Error('Usage: node scripts/smoke-windows.mjs <rowquill.exe>');

const root = await mkdtemp(join(tmpdir(), 'rowquill-smoke-'));
const query = "SELECT json_array_length(snapshot, '$.tabs') || ':' || json_extract(snapshot, '$.layout.explorerHidden') AS value FROM workspace WHERE singleton = 1";
let app;
try {
  app = spawn(executable, [], { windowsHide: true, stdio: ['ignore', 'inherit', 'inherit'], env: {
    ...process.env, ROWQUILL_ACCEPTANCE_WORKSPACE: root, WEBVIEW2_USER_DATA_FOLDER: join(root, 'webview'),
  } });
  await once(app, 'spawn');

  let value, error;
  const deadline = Date.now() + 30_000;
  while (value !== '1:0' && app.exitCode === null && app.signalCode === null && Date.now() < deadline) {
    await sleep(250);
    // A missing, locked or half-created database only means "not yet".
    try {
      const database = new DatabaseSync(join(root, 'workspace.sqlite'), { readOnly: true });
      try {
        value = database.prepare(query).get()?.value;
        error = undefined;
      } finally { database.close(); }
    } catch (caught) { error = caught; }
  }

  if (app.exitCode !== null || app.signalCode !== null) {
    throw new Error(`The app exited early (${app.signalCode ?? app.exitCode}). Last value: ${value}. Last error: ${error?.message}`);
  }
  if (value !== '1:0') throw new Error(`Timed out waiting for workspace 1:0. Last value: ${value}. Last error: ${error?.message}`);
  console.log('Rowquill started and saved its workspace.');
} finally {
  if (app?.pid && app.exitCode === null && app.signalCode === null) {
    const exited = once(app, 'exit');
    app.kill();
    await exited;
  }
  // WebView2 child processes can hold files for a moment; a leftover temp folder must not fail the check.
  await rm(root, { recursive: true, force: true, maxRetries: 8, retryDelay: 200 })
    .catch(caught => console.warn(`Could not remove ${root}: ${caught.code}`));
}

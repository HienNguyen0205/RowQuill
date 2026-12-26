import { spawnSync } from 'node:child_process';

if (!process.env.ROWQUILL_TEST_PG_URL) {
  console.error('ROWQUILL_TEST_PG_URL must point to a test PostgreSQL server.');
  process.exit(1);
}

const sshTests = process.env.ROWQUILL_TEST_PG_TLS_URL && process.env.ROWQUILL_TEST_PG_CA ? ['--test', 'ssh_pg'] : [];
const child = spawnSync('cargo', [
  'test', '--locked', '--no-default-features', '--manifest-path', 'src-tauri/Cargo.toml',
  '--test', 'profiles_pg', '--test', 'query_pg', '--test', 'catalog_pg', '--test', 'table_edits_pg', '--test', 'script_pg', '--test', 'details_pg',
  ...sshTests, '--', '--nocapture',
], { stdio: 'inherit', shell: false });
if (child.error) console.error(child.error.message);
process.exit(child.status ?? 1);

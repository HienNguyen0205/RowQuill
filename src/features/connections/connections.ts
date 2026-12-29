import type { ConnectionProfile, Engine, Environment, SshConfig } from '../../ipc/contracts';

export const environmentLabels: Record<Environment, string> = {
  local: 'Local', development: 'Development', staging: 'Staging', production: 'Production',
};

export const connectionCopy = {
  edit: 'Edit connection', new: 'New connection', description: 'Connect a database and open a SQL console.',
  test: 'Test connection', testing: 'Testing connection…', save: 'Save connection', saving: 'Saving…',
  close: 'Close connection dialog', cancel: 'Cancel', name: 'Name', group: 'Group', host: 'Host', port: 'Port',
  database: 'Database', user: 'User', password: 'Password', remember: 'Remember password', forget: 'Forget saved password',
  tls: 'TLS mode', verify: 'Verify certificate and hostname', disable: 'Disable TLS', caFile: 'Choose CA certificate',
  removeCa: 'Remove custom CA', environment: 'Environment', insecure: 'This connection sends traffic without TLS.',
  profileError: 'Enter a name, host, port, database and user.',
  keepPassword: 'Leave blank to keep the existing credential', testSuccess: 'Connected to',
} as const;

export const engineNames: Record<Engine, string> = { postgres: 'PostgreSQL', mysql: 'MySQL', sqlite: 'SQLite' };

export const engineOf = (profile?: ConnectionProfile | null): Engine => profile?.engine ?? 'postgres';

export function newConnection(engine: Engine = 'postgres'): ConnectionProfile {
  const sqlite = engine === 'sqlite';
  return { id: crypto.randomUUID(), engine, label: `Local ${engineNames[engine]}`, host: sqlite ? '' : 'localhost',
    port: sqlite ? 0 : engine === 'mysql' ? 3306 : 5432, database: engine === 'postgres' ? 'postgres' : '',
    user: engine === 'postgres' ? 'postgres' : '', tls: sqlite ? { mode: 'disabled' } : { mode: 'verifyFull' },
    environment: 'local', saveHistory: true, connectTimeoutSeconds: 10, queryTimeoutSeconds: 120 };
}

export function connectionRequiresReconnect(previous: ConnectionProfile, next: ConnectionProfile) {
  return engineOf(previous) !== engineOf(next) || previous.sqlitePath !== next.sqlitePath || !!previous.sqliteReadOnly !== !!next.sqliteReadOnly ||
    previous.host !== next.host || previous.port !== next.port || previous.database !== next.database ||
    previous.user !== next.user || previous.tls.mode !== next.tls.mode || previous.connectTimeoutSeconds !== next.connectTimeoutSeconds ||
    (previous.queryTimeoutSeconds ?? 120) !== (next.queryTimeoutSeconds ?? 120) ||
    previous.entra?.tenantId !== next.entra?.tenantId || previous.entra?.clientId !== next.entra?.clientId ||
    JSON.stringify(previous.ssh ?? null) !== JSON.stringify(next.ssh ?? null) ||
    (previous.tls.mode === 'verifyFull' && next.tls.mode === 'verifyFull' && previous.tls.caPem !== next.tls.caPem);
}

export function sameEntraTarget(previous: ConnectionProfile | null, next: ConnectionProfile) {
  if (!previous?.entra || !next.entra || previous.id !== next.id) return false;
  const same = (left: string, right: string) => left.trim().toLowerCase() === right.trim().toLowerCase();
  return same(previous.host, next.host) && previous.port === next.port
    && previous.database === next.database && previous.user === next.user
    && same(previous.entra.tenantId, next.entra.tenantId) && same(previous.entra.clientId, next.entra.clientId);
}

export function sameSshCredentialScope(left?: SshConfig | null, right?: SshConfig | null) {
  if (!left || !right) return !left && !right;
  return left.host.trim() === right.host.trim() && left.port === right.port && left.user.trim() === right.user.trim() &&
    left.auth.method === right.auth.method && (left.auth.method !== 'privateKey' || right.auth.method === 'privateKey' && left.auth.path === right.auth.path);
}

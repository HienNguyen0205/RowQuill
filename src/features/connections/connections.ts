import type { ConnectionProfile, Environment, SshConfig } from '../../ipc/contracts';

export const environmentLabels: Record<Environment, string> = {
  local: 'Local', development: 'Development', staging: 'Staging', production: 'Production',
};

export const connectionCopy = {
  edit: 'Edit connection', new: 'New connection', description: 'Connect to PostgreSQL and open a SQL console.',
  emptyTitle: 'No connections yet', emptyDescription: 'Add a PostgreSQL connection to start running SQL.',
  test: 'Test connection', testing: 'Testing connection…', save: 'Save connection', saving: 'Saving…',
  close: 'Close connection dialog', cancel: 'Cancel', name: 'Name', group: 'Group', host: 'Host', port: 'Port',
  database: 'Database', user: 'User', password: 'Password', remember: 'Remember password', forget: 'Forget saved password',
  tls: 'TLS mode', verify: 'Verify certificate and hostname', disable: 'Disable TLS', caFile: 'Choose CA certificate',
  removeCa: 'Remove custom CA', environment: 'Environment', insecure: 'This connection sends traffic without TLS.',
  profileError: 'Enter a name, host, port, database and user.', credentialsHint: 'Stored in Windows Credential Manager.',
  keepPassword: 'Leave blank to keep the existing credential', testSuccess: 'Connected to',
} as const;

export function newConnection(): ConnectionProfile {
  return { id: crypto.randomUUID(), label: 'Local PostgreSQL', host: 'localhost', port: 5432,
    database: 'postgres', user: 'postgres', tls: { mode: 'verifyFull' }, environment: 'local', saveHistory: true, connectTimeoutSeconds: 10 };
}

export function connectionRequiresReconnect(previous: ConnectionProfile, next: ConnectionProfile) {
  return previous.host !== next.host || previous.port !== next.port || previous.database !== next.database ||
    previous.user !== next.user || previous.tls.mode !== next.tls.mode || previous.connectTimeoutSeconds !== next.connectTimeoutSeconds ||
    JSON.stringify(previous.ssh ?? null) !== JSON.stringify(next.ssh ?? null) ||
    (previous.tls.mode === 'verifyFull' && next.tls.mode === 'verifyFull' && previous.tls.caPem !== next.tls.caPem);
}

export function sameSshCredentialScope(left?: SshConfig | null, right?: SshConfig | null) {
  if (!left || !right) return !left && !right;
  return left.host.trim() === right.host.trim() && left.port === right.port && left.user.trim() === right.user.trim() &&
    left.auth.method === right.auth.method && (left.auth.method !== 'privateKey' || right.auth.method === 'privateKey' && left.auth.path === right.auth.path);
}

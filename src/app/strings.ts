import { createContext, useContext } from 'react';
import { viErrors, viMessages, viPatterns, viStrings } from './locales/vi-VN';

export const strings = {
  databaseSearch: 'Database search', backupRestore: 'Backup and restore', usersRoles: 'Users and roles',
  dataGenerator: 'Data generator', dataTransfer: 'Data transfer',
  templates: 'Query templates',
  findObject: 'Find database object',
  history: 'Open query history',
  connectionSafety: 'Connection safety',
  auditLog: 'Local audit log',
  brand: 'RowQuill', connections: 'Connections', editor: 'SQL editor',
  results: 'Query results', palette: 'Command palette', search: 'Search commands',
  noCommands: 'No matching commands', run: 'Run statement', stop: 'Cancel query',
  newConsole: 'New console', newConnection: 'New connection', openFile: 'Open SQL file',
  reopenClosed: 'Reopen closed SQL tab',
  saveFile: 'Save SQL file', toggleTheme: 'Toggle light / dark theme',
  toggleExplorer: 'Toggle connections panel', closeTab: 'Close console', connectFirst: 'Choose a connection to run SQL.',
  statementFirst: 'Place the cursor in a SQL statement or select one.',
  runInProgress: 'This console already has a query in progress.', noRun: 'There is no running query in this console.',
  runScript: 'Run entire SQL script', explain: 'Explain statement', analyze: 'Explain analyze statement',
  format: 'Format SQL', snippets: 'Snippets and bookmarks', bookmark: 'Bookmark editor location',
  usages: 'Find usages in workspace', keymap: 'Keyboard shortcuts', split: 'Toggle side-by-side SQL tab',
  jumpObject: 'Jump to SQL object',
  schemaTools: 'Schema tools',
  compareSchemas: 'Compare schemas',
  inspectSql: 'Inspect SQL',
  renameSql: 'Rename SQL symbol',
  gitWorkspace: 'Git workspace',
  serverActivity: 'Sessions and locks',
  crossSource: 'Cross-source query',
  dashboards: 'Dashboards',
  help: 'RowQuill help', changeLanguage: 'Change interface language',
} as const;

export type StringKey = keyof typeof strings;
export type Locale = 'en-US' | 'vi-VN';
export const LocaleContext = createContext<Locale>('en-US');
export const localizedStrings = (locale: Locale): Record<StringKey, string> => locale === 'vi-VN' ? { ...strings, ...viStrings } : strings;
export function localizeMessage(message: string, locale: string, code?: string) {
  if (locale !== 'vi-VN') return message;
  // Patterns go first: their number would be lost to the generic text of the code.
  const pattern = viPatterns.find(([match]) => match.test(message));
  if (pattern) return message.replace(...pattern);
  return (code ? viErrors[code] : undefined) ?? viMessages[message] ?? message;
}
export const useStrings = () => localizedStrings(useContext(LocaleContext));
export function useMessage() {
  const locale = useContext(LocaleContext);
  return (message: string, code?: string) => localizeMessage(message, locale, code);
}
export const searchKey = (text: string) => text.normalize('NFD').replace(/\p{M}/gu, '').toLowerCase().replaceAll('đ', 'd');

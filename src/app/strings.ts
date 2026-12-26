export const strings = {
  findObject: 'Find database object',
  history: 'Open query history',
  brand: 'Rowquill', workspace: 'SQL workspace', connections: 'Connections', editor: 'SQL editor',
  results: 'Query results', palette: 'Command palette', search: 'Search commands',
  noCommands: 'No matching commands', run: 'Run statement', stop: 'Cancel query',
  newConsole: 'New console', newConnection: 'New connection', openFile: 'Open SQL file',
  saveFile: 'Save SQL file', toggleTheme: 'Toggle light / dark theme',
  toggleExplorer: 'Toggle connections panel', closeTab: 'Close console', connectFirst: 'Choose a connection to run SQL.',
  statementFirst: 'Place the cursor in a SQL statement or select one.',
  runInProgress: 'This console already has a query in progress.', noRun: 'There is no running query in this console.',
  runScript: 'Run entire SQL script', explain: 'Explain statement', analyze: 'Explain analyze statement',
  format: 'Format SQL', snippets: 'Snippets and bookmarks', bookmark: 'Bookmark editor location',
  usages: 'Find usages in workspace', keymap: 'Keyboard shortcuts', split: 'Toggle side-by-side SQL tab',
  jumpObject: 'Jump to SQL object',
} as const;

export type StringKey = keyof typeof strings;

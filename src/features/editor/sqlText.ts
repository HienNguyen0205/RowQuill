export function importSqlText(text: string) {
  const windowsLines = text.match(/\r\n/g)?.length ?? 0;
  const totalLines = text.match(/\r\n|[\r\n]/g)?.length ?? 0;
  return { text: text.replace(/\r\n?/g, '\n'), eol: windowsLines > 0 && windowsLines >= totalLines - windowsLines ? '\r\n' : '\n' } as const;
}

export function exportSqlText(text: string, eol: '\n' | '\r\n') {
  return eol === '\n' ? text : text.replace(/\n/g, '\r\n');
}

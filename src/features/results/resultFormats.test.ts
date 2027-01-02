import { expect, it } from 'vitest';
import { formatCells } from './resultFormats';

it('keeps exact text and null in JSON and gives repeated headers distinct keys', () => {
  const text = formatCells('json', ['x', 'x', 'x_2', ''], [['9223372036854775807', '', null, '001']]);
  expect(JSON.parse(text)).toEqual([{ x: '9223372036854775807', x_3: '', x_2: null, column_4: '001' }]);
  expect(formatCells('json', ['n'], [])).toBe('[]');
});

it('escapes Markdown cells and keeps newlines in the same row', () => {
  expect(formatCells('markdown', ['name|id', 'note'], [['<b>x</b>', 'a\\b|c\r\n**bold**'], [null, '']]))
    .toBe('| name\\|id | note |\n| --- | --- |\n| &lt;b&gt;x&lt;/b&gt; | a\\\\b\\|c<br>\\*\\*bold\\*\\* |\n| NULL |  |\n');
});

it('quotes INSERT targets and preserves null, empty, backslashes and leading zeros', () => {
  expect(formatCells('insert', ['n"o', 'note', 'empty', 'missing'], [['001', "O'Reilly\\a", '', null]],
    { engine: 'postgres', schema: 's', table: 'order.lines' }))
    .toBe(`INSERT INTO "s"."order.lines" ("n""o", "note", "empty", "missing") VALUES\n('001', E'O''Reilly\\\\a', '', NULL);\n`);
  expect(formatCells('insert', ['note'], [['a\\b'], ["a'b"]],
    { engine: 'mysql', schema: 'sales', table: 'a`b' }))
    .toBe("INSERT INTO `sales`.`a``b` (`note`) VALUES\n(CONVERT(X'615c62' USING utf8mb4)),\n('a''b');\n");
  expect(formatCells('insert', ['note'], [['a\0b']], { engine: 'sqlite', schema: '', table: 't' }))
    .toContain("CAST(X'610062' AS TEXT)");
});

it('rejects INSERT with empty or duplicate columns or a missing destination', () => {
  const target = { engine: 'postgres' as const, schema: '', table: 'orders' };
  expect(() => formatCells('insert', ['n', 'n'], [['1', '2']], target)).toThrow(/distinct column names/);
  expect(() => formatCells('insert', [''], [['1']], target)).toThrow(/distinct column names/);
  expect(() => formatCells('insert', ['n'], [['1']], { ...target, table: '' })).toThrow(/destination table/);
});

it('writes binary cells as bytes and leaves text that looks like hex alone', () => {
  const rows = [['0x4142', '0x4142', '0x']];
  const binary = (_: number, column: number) => column > 0;
  for (const engine of ['mysql', 'sqlite'] as const) {
    expect(formatCells('insert', ['note', 'body', 'empty'], rows, { engine, schema: '', table: 't' }, binary))
      .toContain("('0x4142', X'4142', X'')");
  }
  expect(formatCells('insert', ['note', 'body', 'empty'], rows, { engine: 'postgres', schema: '', table: 't' }, binary))
    .toContain("('0x4142', decode('4142', 'hex'), decode('', 'hex'))");
});

it('refuses an INSERT when a binary cell was shortened for display', () => {
  const target = { engine: 'mysql' as const, schema: '', table: 't' };
  expect(() => formatCells('insert', ['body'], [['0x4142… (70000 bytes)']], target, () => true)).toThrow(/64 KiB/);
});

it('preserves a mask marker as a different value from NULL or marker-shaped text', () => {
  const rows = [['••••', null, '••••']];
  const masked = (_: number, column: number) => column === 0;
  const columns = ['masked', 'null', 'text'];
  expect(JSON.parse(formatCells('json', columns, rows, undefined, undefined, masked))).toEqual([
    { masked: { kind: 'masked', display: '••••' }, null: null, text: '••••' },
  ]);
  expect(() => formatCells('insert', columns, rows, { engine: 'postgres', schema: '', table: 'items' }, undefined, masked)).toThrow(/masked values/);
});

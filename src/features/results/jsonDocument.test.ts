import { expect, test } from 'vitest';
import { parseJsonDocument } from './jsonDocument';

test('g01_parse_json_document retains exact numbers and key order', () => {
  const document = parseJsonDocument('{"b":9007199254740993,"a":null}');
  expect(document.pretty).toBe('{\n  "b": 9007199254740993,\n  "a": null\n}');
  expect(document.tree?.children?.map(node => node.path)).toEqual(['/b', '/a']);
});

test('g01 reject duplicates, syntax errors and deep documents without producing editable output', () => {
  expect(parseJsonDocument('{"x":1,"\\u0078":2}').issue?.code).toBe('duplicate');
  expect(parseJsonDocument('{\n"x":}').issue).toMatchObject({ code: 'syntax', line: 2, column: 5 });
  expect(parseJsonDocument('['.repeat(65) + ']'.repeat(65)).issue?.code).toBe('limit');
  expect(parseJsonDocument('"x'.padEnd(1024 * 1024 + 1, 'x')).issue?.code).toBe('limit');
});

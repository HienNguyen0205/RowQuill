import { expect, test } from 'vitest';
import { expandTemplate, variablesForTemplate } from './template';

test('e06_expand_template quotes SQL identifiers and preserves value parameters', () => {
  expect(expandTemplate('FROM {{table}} WHERE id=:id', { table: 'order' }, 'postgres')).toBe('FROM "order" WHERE id=:id');
  expect(expandTemplate('SELECT {{column}} FROM {{table}}', { table: ['weird.db', 'order'], column: 'Last name' }, 'postgres'))
    .toBe('SELECT "Last name" FROM "weird.db"."order"');
});

test('e06 ignores template syntax in literal SQL and rejects missing catalog values', () => {
  expect(variablesForTemplate("SELECT '{{table}}', $$ {{column}} $$ /* {{column}} */ FROM {{table}}", 'postgres')).toEqual(['table']);
  expect(() => expandTemplate('SELECT * FROM {{table}}', {}, 'sqlite')).toThrow();
  expect(() => expandTemplate('SELECT * FROM {{expression}}', {}, 'sqlite')).toThrow();
});

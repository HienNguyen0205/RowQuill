import { expect, test } from 'vitest';
import { recordFields } from './RecordView';

test('g04_record_fields keeps duplicate names tied to their ordinals', () => {
  const fields = recordFields({ rowIds: [3], columnIds: [0, 1], columns: [{ id: 0, label: 'x' }, { id: 1, label: 'x' }], cell: (row, column) => row + ':' + column, scope: 'loaded', truncated: false }, 3);
  expect(fields.map(field => [field.id, field.value])).toEqual([[0, '3:0'], [1, '3:1']]);
});

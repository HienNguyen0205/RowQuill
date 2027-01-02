import { expect, it } from 'vitest';
import type { ObjectRef, RelationShape, SchemaSnapshot } from '../../ipc/contracts';
import { diagramExportGraph } from './diagramExport';
import { diagramGraph, diagramRasterSize, layoutDiagram, relationKey } from './diagramLayout';
import { addQuerySource, emptySelect } from './queryDesign';

const scope: ObjectRef = { connectionId: 'fixture', database: 'fixture', schema: 'main', kind: 'schema', name: 'main' };
const object = (name: string): ObjectRef => ({ ...scope, kind: 'table', name });
const relation = (name: string, target?: string): RelationShape => ({
  object: object(name), columns: ['part1', 'part2'].map(name => ({ name, dataType: 'integer', nullable: false, defaultValue: null, special: null, collation: null })),
  primaryKey: ['part1', 'part2'], definitions: {}, plainTable: true,
  foreignKeys: target ? [{ name: 'pair_fk', columns: ['part1', 'part2'], target: object(target), targetColumns: ['part1', 'part2'], rules: '' }] : [],
});
const snapshot = (relations: RelationShape[]): SchemaSnapshot => ({ scope, engine: 'sqlite', relations });

it('m01_layout_diagram keeps saved coordinates and composite edges through cycles and self relationships', () => {
  const initial = snapshot([relation('alpha', 'beta'), relation('beta', 'alpha'), relation('self', 'self')]);
  const arranged = layoutDiagram(initial, {});
  expect(layoutDiagram(snapshot([...initial.relations].reverse()), {})).toEqual(arranged);
  const key = relationKey(object('alpha'));
  const saved = { ...arranged, [key]: { ...arranged[key], collapsed: true } };
  const updated = snapshot([...initial.relations, relation('new table')]);
  const restored = layoutDiagram(updated, saved);
  expect(restored).toMatchObject(saved);
  expect(Object.values(restored)).toHaveLength(4);
  expect(new Set(Object.values(restored).map(({ x, y }) => `${x}:${y}`)).size).toBe(4);
  const graph = diagramGraph(updated.relations, restored);
  expect(graph.edges).toHaveLength(3);
  expect(graph.edges).toContainEqual(expect.objectContaining({ from: key, label: 'pair_fk: part1, part2 → beta (part1, part2)' }));
  expect(graph.edges).toContainEqual(expect.objectContaining({ from: relationKey(object('self')), to: relationKey(object('self')) }));
  expect(diagramExportGraph(graph).cards.find(card => card.name === 'alpha')?.columns).toEqual([]);
});

it('m01_layout_diagram caps relations and image pixels', () => {
  const tables = Array.from({ length: 201 }, (_, index) => relation(`${index}`));
  expect(Object.keys(layoutDiagram(snapshot(tables.slice(1)), {}))).toHaveLength(200);
  expect(() => layoutDiagram(snapshot(tables), {})).toThrow('up to 200');
  const image = diagramRasterSize(20_000, 20_000);
  expect(image.width * image.height).toBeLessThanOrEqual(16_000_000);
});

it('m02 attaches every column of a composite FK when adding a self join from the diagram', () => {
  const shape = relation('node', 'node');
  const schema = snapshot([shape]);
  const first = addQuerySource(emptySelect, schema, shape.object);
  const twice = addQuerySource(first, schema, shape.object);
  expect(twice.sources.map(source => source.alias)).toEqual(['t1', 't2']);
  expect(twice.sources[1].join?.pairs).toEqual([
    { left: { source: 1, name: 'part1' }, right: { source: 2, name: 'part1' } },
    { left: { source: 1, name: 'part2' }, right: { source: 2, name: 'part2' } },
  ]);
});

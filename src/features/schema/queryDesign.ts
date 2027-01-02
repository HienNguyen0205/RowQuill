import type { ObjectRef, QueryParameterValues, SchemaSnapshot } from '../../ipc/contracts';
import { relationKey } from './diagramLayout';

export interface Column { source: number; name: string }
export interface JoinPair { left: Column; right: Column }
export interface Source { id: number; object: ObjectRef; alias: string; join: { kind: 'inner' | 'left'; pairs: JoinPair[] } | null }
export type Aggregate = 'count' | 'sum' | 'avg' | 'min' | 'max';
export interface Expression { column: Column | null; aggregate: Aggregate | null }
export interface Projection { expression: Expression; alias: string | null }
export type Operator = 'eq' | 'ne' | 'lt' | 'le' | 'gt' | 'ge' | 'like' | 'isNull' | 'isNotNull';
export interface Predicate { id: number; expression: Expression; operator: Operator; valueKind: 'auto' | 'text' | 'number' }
export interface Sort { expression: Expression; descending: boolean }
export interface SelectModel {
  sources: Source[]; projections: Projection[]; predicates: Predicate[]; groupBy: Column[]; having: Predicate[]; orderBy: Sort[]; limit: number | null;
}
export interface QueryDraft { sql: string; parameters: string[]; bindings: QueryParameterValues }

export const emptySelect: SelectModel = { sources: [], projections: [], predicates: [], groupBy: [], having: [], orderBy: [], limit: null };

export function addQuerySource(model: SelectModel, snapshot: SchemaSnapshot, object: ObjectRef): SelectModel {
  const shape = snapshot.relations.find(relation => relationKey(relation.object) === relationKey(object));
  if (!shape || model.sources.length >= 12) return model;
  let id = 1;
  while (model.sources.some(source => source.id === id || source.alias.toLowerCase() === `t${id}`)) id++;
  const source: Source = { id, object: shape.object, alias: `t${id}`, join: model.sources.length ? { kind: 'inner', pairs: [] } : null };
  for (const option of suggestedJoins(snapshot, model.sources, source)) {
    if (source.join) source.join.pairs = option.pairs;
    break;
  }
  const first = shape.columns[0];
  const projections = !model.sources.length && first ? [{ expression: { column: { source: id, name: first.name }, aggregate: null }, alias: null }] : model.projections;
  return { ...model, sources: [...model.sources, source], projections };
}

export function suggestedJoins(snapshot: SchemaSnapshot, earlier: Source[], joining: Source) {
  const shape = snapshot.relations.find(relation => relationKey(relation.object) === relationKey(joining.object));
  if (!shape) return [];
  return earlier.flatMap(source => {
    const prior = snapshot.relations.find(relation => relationKey(relation.object) === relationKey(source.object));
    if (!prior) return [];
    const incoming = shape.foreignKeys.filter(key => relationKey(key.target) === relationKey(prior.object));
    const outgoing = prior.foreignKeys.filter(key => relationKey(key.target) === relationKey(shape.object));
    return [...incoming.map(key => ({ key, left: key.targetColumns, right: key.columns })), ...outgoing.map(key => ({ key, left: key.columns, right: key.targetColumns }))]
      .filter(({ left, right }) => left.length > 0 && left.length === right.length && left.every(name => prior.columns.some(column => column.name === name)) && right.every(name => shape.columns.some(column => column.name === name)))
      .map(({ key, left, right }) => ({ label: `${source.alias} · ${key.name} (${left.join(', ')} → ${right.join(', ')})`, pairs: left.map((name, index) => ({ left: { source: source.id, name }, right: { source: joining.id, name: right[index] } })) }));
  });
}

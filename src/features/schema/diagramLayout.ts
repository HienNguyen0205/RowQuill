import type { ObjectRef, RelationShape, SchemaSnapshot } from '../../ipc/contracts';

export const DIAGRAM_TABLE_LIMIT = 200;
export const DIAGRAM_PIXEL_LIMIT = 16_000_000;
export const DIAGRAM_POSITION_LIMIT = 20_000;
export const CARD_WIDTH = 230;
export const CARD_HEADER = 40;
export const COLUMN_HEIGHT = 23;
const MAX_COLUMNS = 7;
const GAP = 65;
const MARGIN = 26;

export interface Position { x: number; y: number; collapsed?: boolean }
export type Positions = Record<string, Position>;

export function relationKey(object: ObjectRef) {
  return JSON.stringify([object.connectionId, object.database, object.schema ?? null, object.kind, object.name]);
}

const textOrder = (left: string, right: string) => left < right ? -1 : left > right ? 1 : 0;
const validPosition = (position: Position | undefined): position is Position => !!position && [position.x, position.y].every(value => Number.isInteger(value) && value >= 0 && value <= DIAGRAM_POSITION_LIMIT);

export function cardHeight(relation: RelationShape, collapsed = false) {
  return CARD_HEADER + (collapsed ? 0 : 10 + Math.min(relation.columns.length, MAX_COLUMNS) * COLUMN_HEIGHT + (relation.columns.length > MAX_COLUMNS ? 19 : 0));
}

function relatedOrder(relations: RelationShape[]) {
  const keys = new Map(relations.map(relation => [relationKey(relation.object), relation]));
  const indices = new Map<string, number>();
  const stack: string[] = [];
  const onStack = new Set<string>();
  const ordered: string[] = [];

  // Tarjan visits dependency components first and keeps each cycle together.
  function visit(key: string): number {
    const index = indices.size;
    indices.set(key, index);
    stack.push(key);
    onStack.add(key);
    let low = index;
    const targets = keys.get(key)!.foreignKeys.map(fk => relationKey(fk.target)).filter(target => keys.has(target)).sort(textOrder);
    for (const target of targets) {
      if (!indices.has(target)) low = Math.min(low, visit(target));
      else if (onStack.has(target)) low = Math.min(low, indices.get(target)!);
    }
    if (low === index) {
      const component: string[] = [];
      while (stack.length) {
        const member = stack.pop()!;
        onStack.delete(member);
        component.push(member);
        if (member === key) break;
      }
      ordered.push(...component.sort(textOrder));
    }
    return low;
  }

  for (const key of [...keys.keys()].sort(textOrder)) if (!indices.has(key)) visit(key);
  return ordered.map(key => keys.get(key)!);
}

export function layoutDiagram(schema: SchemaSnapshot, saved: Positions): Positions {
  if (DIAGRAM_TABLE_LIMIT < schema.relations.length) throw new Error('This diagram supports up to 200 relations.');
  const result: Positions = {};
  const occupied: (Position & { height: number })[] = [];
  const relations = relatedOrder(schema.relations);
  for (const relation of relations) {
    const key = relationKey(relation.object);
    const position = saved[key];
    if (!validPosition(position)) continue;
    result[key] = position;
    occupied.push({ ...position, height: cardHeight(relation, position.collapsed) });
  }
  const rowHeight = CARD_HEADER + 10 + MAX_COLUMNS * COLUMN_HEIGHT + 19 + GAP;
  const columns = Math.min(8, Math.max(3, Math.ceil(Math.sqrt(relations.length))));
  let slot = 0;
  for (const relation of relations) {
    const key = relationKey(relation.object);
    if (result[key]) continue;
    const height = cardHeight(relation);
    let candidate: Position;
    do {
      candidate = { x: MARGIN + slot % columns * (CARD_WIDTH + GAP), y: MARGIN + Math.floor(slot / columns) * rowHeight };
      slot++;
    } while (occupied.some(rect => candidate.x < rect.x + CARD_WIDTH + GAP / 2 && candidate.x + CARD_WIDTH + GAP / 2 > rect.x
      && candidate.y < rect.y + rect.height + GAP / 2 && candidate.y + height + GAP / 2 > rect.y));
    result[key] = candidate;
    occupied.push({ ...candidate, height });
  }
  return result;
}

export interface DiagramCard { key: string; relation: RelationShape; position: Position; height: number }
export interface DiagramEdge { from: string; to: string; label: string; x1: number; y1: number; bend1: number; bend2: number; x2: number; y2: number }

export function diagramGraph(relations: RelationShape[], positions: Positions) {
  const cards = relations.flatMap(relation => {
    const key = relationKey(relation.object);
    const position = positions[key];
    return position ? [{ key, relation, position, height: cardHeight(relation, position.collapsed) }] : [];
  });
  const byKey = new Map(cards.map(card => [card.key, card]));
  const edges: DiagramEdge[] = [];
  for (const from of cards) {
    for (const fk of from.relation.foreignKeys) {
      const to = byKey.get(relationKey(fk.target));
      if (!to) continue;
      const anchor = (card: DiagramCard, name: string) => {
        const index = card.position.collapsed ? -1 : card.relation.columns.findIndex(column => column.name === name);
        return card.position.y + (index >= 0 && index < MAX_COLUMNS ? CARD_HEADER + 16 + index * COLUMN_HEIGHT : 20);
      };
      const y1 = anchor(from, fk.columns[0]);
      let y2 = anchor(to, fk.targetColumns[0]);
      const sameColumn = Math.abs(from.position.x - to.position.x) < CARD_WIDTH / 2;
      const right = to.position.x > from.position.x;
      const x1 = from.position.x + (sameColumn || right ? CARD_WIDTH : 0);
      const x2 = to.position.x + (sameColumn || !right ? CARD_WIDTH : 0);
      const bend = sameColumn ? Math.max(x1, x2) + 35 : (x1 + x2) / 2;
      if (from === to && y1 === y2) y2 += 13;
      const label = `${fk.name}: ${fk.columns.join(', ')} → ${to.relation.object.name} (${fk.targetColumns.join(', ')})`;
      edges.push({ from: from.key, to: to.key, label, x1, y1, bend1: bend, bend2: bend, x2, y2 });
    }
  }
  return {
    cards, edges,
    width: Math.max(1, ...cards.map(card => card.position.x + CARD_WIDTH + MARGIN), ...edges.map(edge => Math.max(edge.bend1, edge.bend2) + MARGIN)),
    height: Math.max(1, ...cards.map(card => card.position.y + card.height + MARGIN)),
  };
}

export const shownColumns = (card: DiagramCard) => card.position.collapsed ? [] : card.relation.columns.slice(0, MAX_COLUMNS);

export function diagramRasterSize(width: number, height: number) {
  const scale = Math.min(1, Math.sqrt(DIAGRAM_PIXEL_LIMIT / (width * height)), 16_384 / Math.max(width, height));
  return { width: Math.max(1, Math.floor(width * scale)), height: Math.max(1, Math.floor(height * scale)) };
}

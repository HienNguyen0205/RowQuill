import type { CatalogPage, ConnectionProfile, Engine, ObjectRef } from '../../ipc/contracts';

export function objectKey(object: ObjectRef) {
  return JSON.stringify([object.connectionId, object.database, object.schema ?? '', object.kind, object.relation ?? '', object.name, object.kind === 'function' ? object.dataType ?? '' : '']);
}

export const quoteIdentifier = (name: string, engine: Engine = 'postgres') => {
  const delimiter = engine === 'mysql' ? '`' : '"';
  return delimiter + name.replaceAll(delimiter, delimiter + delimiter) + delimiter;
};

export function qualifiedName(object: ObjectRef, engine: Engine = 'postgres') {
  if (object.kind === 'database' || object.kind === 'schema') return quoteIdentifier(object.name, engine);
  const qualified = [object.schema, object.relation, object.name].filter((part): part is string => !!part).map(part => quoteIdentifier(part, engine)).join('.');
  return object.kind === 'function' ? `${qualified}(${object.dataType ?? ''})` : qualified;
}

export function databaseRef(profile: ConnectionProfile): ObjectRef {
  return { connectionId: profile.id, database: profile.database, name: profile.database, kind: 'database' };
}

export function withCatalogPage(current: CatalogPage | undefined, incoming: CatalogPage) {
  return current && current.generation > incoming.generation ? current : incoming;
}

export function isInScope(parent: ObjectRef, child: ObjectRef) {
  if (parent.connectionId !== child.connectionId || parent.database !== child.database) return false;
  if (parent.kind === 'database') return child.kind !== 'database';
  if (parent.schema !== child.schema) return false;
  if (parent.kind === 'schema') return child.kind !== 'schema';
  return child.kind === 'column' && child.relation === parent.name;
}

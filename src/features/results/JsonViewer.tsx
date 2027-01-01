import { useMemo, useState } from 'react';
import { useMessage } from '../../app/strings';
import { parseJsonDocument, type JsonNode } from './jsonDocument';

function matchingPath(node: JsonNode, filter: string, matches: Set<string>): boolean {
  let matched = (node.label + ' ' + node.text).toLowerCase().includes(filter);
  for (const child of node.children ?? []) {
    if (matchingPath(child, filter, matches)) matched = true;
  }
  if (matched) matches.add(node.path);
  return matched;
}

function Branch({ node, matches, copy }: { node: JsonNode; matches: Set<string> | null; copy: (path: string) => void }) {
  const t = useMessage();
  const [expanded, setExpanded] = useState(node.path === '');
  if (matches && !matches.has(node.path)) return null;
  const open = matches !== null || expanded;
  const shortText = node.text.length > 300 ? node.text.slice(0, 300) + '…' : node.text;
  return <li>
    {node.children?.length
      ? <button type="button" className="quiet-button" aria-expanded={open} disabled={!!matches} onClick={() => setExpanded(!expanded)}>{open ? '▾' : '▸'} {node.label}</button>
      : <strong>{node.label}</strong>}
    {' '}<code>{shortText}{node.children ? (node.text === '{' ? '…}' : '…]') : ''}</code>
    {' '}<button type="button" className="quiet-button" title={node.path || t('Root JSON Pointer')} onClick={() => copy(node.path)}>{t('Copy path')}</button>
    {!!node.children?.length && open && <ul>{node.children.map(child => <Branch key={child.path} node={child} matches={matches} copy={copy} />)}</ul>}
  </li>;
}

export function JsonViewer({ raw, copy }: { raw: string; copy: (text: string) => void }) {
  const t = useMessage();
  const [search, setSearch] = useState('');
  const doc = useMemo(() => parseJsonDocument(raw), [raw]);
  const matches = useMemo(() => {
    if (!doc.tree || !search.trim()) return null;
    const found = new Set<string>();
    matchingPath(doc.tree, search.trim().toLowerCase(), found);
    return found;
  }, [doc, search]);
  if (doc.issue) return <p role="status">{jsonIssue(doc.issue, t)}</p>;
  return <>
    <div className="json-controls">
      <input value={search} aria-label={t('Find in JSON')} placeholder={t('Find in JSON')} onChange={event => setSearch(event.target.value)} />
      <button type="button" className="quiet-button" onClick={() => copy(doc.pretty!)}>{t('Copy formatted JSON')}</button>
    </div>
    {matches?.size === 0 && <p role="status">{t('No JSON matches.')}</p>}
    {doc.tree && <ul className="json-tree"><Branch node={doc.tree} matches={matches} copy={copy} /></ul>}
  </>;
}

export function jsonIssue(issue: NonNullable<ReturnType<typeof parseJsonDocument>['issue']>, t: ReturnType<typeof useMessage>) {
  if (issue.code === 'limit') return t('JSON exceeds 1 MiB or 64 levels. View the raw value.');
  if (issue.code === 'duplicate') return t('JSON contains duplicate keys. View the raw value.');
  return t('Invalid JSON at line {line}, column {column}.').replace('{line}', String(issue.line)).replace('{column}', String(issue.column));
}

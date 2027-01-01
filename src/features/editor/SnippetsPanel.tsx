import { useState } from 'react';
import type { Bookmark, Snippet } from '../../ipc/contracts';
import { useMessage } from '../../app/strings';
import { TableDialog } from '../table/EditDiff';

export function SnippetsPanel({ sql, snippets, bookmarks, close, save, remove, open, jump, removeBookmark, openTemplates }: {
  sql: string; snippets: Snippet[]; bookmarks: Bookmark[]; close: () => void; save: (title: string, sql: string) => void;
  remove: (id: string) => void; open: (snippet: Snippet) => void; jump: (bookmark: Bookmark) => void; removeBookmark: (bookmark: Bookmark) => void;
  openTemplates?: () => void;
}) {
  const [name, setName] = useState('');
  const [query, setQuery] = useState('');
  const t = useMessage();
  return <TableDialog title="Snippets and bookmarks" description="Reuse saved SQL and jump to a marked location." onClose={close}>
    <div className="table-dialog-content productivity-list">
      {openTemplates && <button type="button" className="quiet-button" onClick={openTemplates}>{t('Query templates')}</button>}
      <form onSubmit={event => { event.preventDefault(); if (name.trim() && sql.trim()) { save(name.trim(), sql); setName(''); } }}>
        <input aria-label={t('Snippet name')} placeholder={t('Snippet name')} maxLength={80} value={name} onChange={event => setName(event.target.value)} />
        <button className="quiet-button" disabled={!name.trim() || !sql.trim() || snippets.length >= 100}>{t('Save current SQL')}</button>
      </form>
      <input aria-label={t('Filter snippets and bookmarks')} placeholder={t('Filter snippets and bookmarks')} data-autofocus value={query} onChange={event => setQuery(event.target.value)} />
      {snippets.filter(item => `${item.title} ${item.sql}`.toLowerCase().includes(query.toLowerCase())).map(item => <article key={item.id}>
        <button className="quiet-button" onClick={() => open(item)}>{item.title}</button><button className="quiet-button" aria-label={t('Remove snippet {name}').replace('{name}', () => item.title)} onClick={() => remove(item.id)}>{t('Remove')}</button>
      </article>)}
      {bookmarks.filter(item => item.label.toLowerCase().includes(query.toLowerCase())).map(item => <article key={`${item.tabId}:${item.selection.focusUtf16}`}>
        <button className="quiet-button" onClick={() => jump(item)}>{item.label}</button><button className="quiet-button" aria-label={t('Remove bookmark {name}').replace('{name}', () => item.label)} onClick={() => removeBookmark(item)}>{t('Remove')}</button>
      </article>)}
    </div>
  </TableDialog>;
}

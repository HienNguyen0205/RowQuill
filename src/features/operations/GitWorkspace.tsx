import { FileCode2, FolderOpen, GitBranch, LoaderCircle, RefreshCw, Search } from 'lucide-react';
import { useEffect, useRef, useState, type KeyboardEvent } from 'react';
import { useMessage } from '../../app/strings';
import { chooseGitWorkspace, gitWorkspaceDiff, gitWorkspaceStatus, openGitSql } from '../../ipc/client';
import { errorMessage, type GitChange, type GitFile, type GitLayer, type GitPatch, type GitSelection, type SqlFile } from '../../ipc/contracts';
import { TableDialog } from '../table/EditDiff';
import './operations.css';

const changeNames: Record<GitChange, string> = {
  added: 'Added', modified: 'Modified', deleted: 'Deleted', renamed: 'Renamed', untracked: 'Untracked', typeChanged: 'Type changed',
};

function defaultLayer(file?: GitFile): GitLayer { return file?.working || !file?.staged ? 'working' : 'staged'; }

export function GitWorkspace({ selection, onSelect, onOpen, onClose }: {
  selection?: GitSelection; onSelect: (selection: GitSelection) => void; onOpen: (file: SqlFile) => void; onClose: () => void;
}) {
  const t = useMessage();
  const initial = useRef(selection);
  const [path, setPath] = useState(selection?.files[0]?.path ?? '');
  const [layer, setLayer] = useState<GitLayer>(defaultLayer(selection?.files[0]));
  const [filter, setFilter] = useState('');
  const [patch, setPatch] = useState<GitPatch>();
  const [busy, setBusy] = useState(!!selection);
  const [fresh, setFresh] = useState(!selection);
  const [patchBusy, setPatchBusy] = useState(false);
  const [error, setError] = useState('');
  const [patchError, setPatchError] = useState('');
  const list = useRef<HTMLDivElement>(null);
  const file = fresh ? selection?.files.find(file => file.path === path) : undefined;
  const files = (fresh ? selection?.files ?? [] : []).filter(file => file.path.toLowerCase().includes(filter.trim().toLowerCase()));
  const tabbablePath = files.some(file => file.path === path) ? path : files[0]?.path;

  useEffect(() => {
    setPatch(undefined);
    setPatchError('');
    if (!selection || !file) { setPatchBusy(false); return; }
    let active = true;
    setPatchBusy(true);
    void gitWorkspaceDiff(selection.repositoryId, file.path, layer)
      .then(value => { if (active) setPatch(value); })
      .catch(issue => { if (active) setPatchError(errorMessage(issue)); })
      .finally(() => { if (active) setPatchBusy(false); });
    return () => { active = false; };
  }, [selection, file, layer]);

  useEffect(() => {
    const saved = initial.current;
    if (!saved) return;
    let active = true;
    void gitWorkspaceStatus(saved.repositoryId).then(snapshot => {
      if (!active) return;
      onSelect({ ...snapshot, repositoryId: saved.repositoryId });
      selectFile(snapshot.files.find(file => file.path === saved.files[0]?.path) ?? snapshot.files[0]);
      setFresh(true);
    }).catch(issue => { if (active) setError(errorMessage(issue)); })
      .finally(() => { if (active) setBusy(false); });
    return () => { active = false; };
  }, [onSelect]);

  function selectFile(next?: GitFile) {
    setPath(next?.path ?? '');
    setLayer(defaultLayer(next));
  }

  function moveFile(event: KeyboardEvent<HTMLButtonElement>, position: number) {
    if (!['ArrowDown', 'ArrowUp', 'Home', 'End'].includes(event.key)) return;
    event.preventDefault();
    const next = event.key === 'Home' ? 0 : event.key === 'End' ? files.length - 1
      : Math.max(0, Math.min(files.length - 1, position + (event.key === 'ArrowDown' ? 1 : -1)));
    selectFile(files[next]);
    list.current?.querySelectorAll<HTMLButtonElement>('button')[next]?.focus();
  }

  async function perform(action: () => Promise<void>) {
    setError(''); setBusy(true);
    try { await action(); }
    catch (issue) { setError(errorMessage(issue)); }
    finally { setBusy(false); }
  }

  async function choose() {
    await perform(async () => {
      const next = await chooseGitWorkspace();
      if (!next) return;
      onSelect(next); setFilter(''); selectFile(next.files[0]); setFresh(true);
    });
  }

  async function refresh() {
    if (!selection || busy) return;
    setFresh(false);
    await perform(async () => {
      const next = await gitWorkspaceStatus(selection.repositoryId);
      onSelect({ ...next, repositoryId: selection.repositoryId });
      const current = next.files.find(file => file.path === path);
      if (!current || (!current[layer] && !current.conflicted)) selectFile(current ?? next.files[0]);
      setFresh(true);
    });
  }

  return <TableDialog title="Git workspace" onClose={onClose} busy={busy} className="operations-dialog">
    <div onKeyDown={event => {
      if (event.key === 'F5') { event.preventDefault(); void refresh(); }
    }}>
    <div className="operations-toolbar">
      <button className="quiet-button" data-autofocus disabled={busy} onClick={() => void choose()}><FolderOpen size={16} />{t('Choose repository folder')}</button>
      {selection && <><span className="operations-branch"><GitBranch size={15} />{selection.branch}</span>
        <span className="operations-path" title={selection.root}>{selection.root}</span>
        <button className="quiet-button" disabled={busy} onClick={() => void refresh()}><RefreshCw size={15} />{t('Refresh changes')}</button></>}
    </div>
    {error && <p className="notice-error operations-message" role="alert">{error}</p>}
    {busy && !fresh && <p className="operations-message" role="status"><LoaderCircle size={15} className="spin" />{t('Reading repository status…')}</p>}
    {!selection && <p className="operations-message">{t('Choose the root of a Git working tree to review SQL changes.')}</p>}
    {selection && fresh && <>
      <div className="operations-body git-workspace-body">
        <div className="operations-list">
          <label className="operations-search"><Search size={15} /><input aria-label={t('Filter SQL files')} placeholder={t('Filter SQL files')} value={filter} onChange={event => setFilter(event.target.value)} /></label>
          <div className="git-files" ref={list} aria-label={t('Changed SQL files')}>
            {files.map((candidate, position) => <button type="button" key={candidate.path} aria-pressed={file?.path === candidate.path}
              tabIndex={candidate.path === tabbablePath ? 0 : -1}
              onClick={() => selectFile(candidate)} onKeyDown={event => moveFile(event, position)}>
              <FileCode2 size={15} /><span title={candidate.path}>{candidate.path}</span>
              <small>{t(candidate.conflicted ? 'Conflicted' : changeNames[candidate.working ?? candidate.staged ?? 'modified'])}</small>
            </button>)}
            {!files.length && <p className="operations-message">{t('No matching SQL changes.')}</p>}
          </div>
        </div>
        <section className="git-review" aria-label={t('Review SQL changes')}>
          {file ? <>
            <div className="operations-toolbar git-review-toolbar">
              <button className="quiet-button" aria-pressed={layer === 'working'} disabled={!file.working && !file.conflicted} onClick={() => setLayer('working')}>{t('Working tree')}</button>
              <button className="quiet-button" aria-pressed={layer === 'staged'} disabled={!file.staged} onClick={() => setLayer('staged')}>{t('Staged')}</button>
              <button className="primary-button operations-tail" disabled={busy || file.working === 'deleted' || (file.staged === 'deleted' && !file.working)} onClick={() => void perform(async () => onOpen(await openGitSql(selection.repositoryId, file.path)))}>{t('Open in editor')}</button>
            </div>
            {patchBusy && <p role="status" className="operations-message"><LoaderCircle size={15} className="spin" />{t('Reading SQL diff…')}</p>}
            {patchError && <p className="notice-error operations-message" role="alert">{patchError}</p>}
            {patch?.text && <pre className="git-patch" tabIndex={0} aria-label={t('SQL patch')}>{patch.text.replace(/\n$/, '').split('\n').map((line, index) => (
              <span key={index} className={line.startsWith('+') && !line.startsWith('+++') ? 'git-added' : line.startsWith('-') && !line.startsWith('---') ? 'git-removed' : line.startsWith('@@') ? 'git-hunk' : undefined}>{line}{'\n'}</span>
            ))}</pre>}
            {patch && !patch.text && <p className="operations-message">{t('No text diff in this layer.')}</p>}
            {patch?.truncated && <p className="operations-message" role="status">{t('The SQL patch preview reached its size limit.')}</p>}
          </> : <p className="operations-message">{t('Select a changed SQL file to review it.')}</p>}
        </section>
      </div>
      {selection.truncated && <p className="operations-message" role="status">{t('Showing the first 400 changed SQL files.')}</p>}
    </>}
    </div>
  </TableDialog>;
}

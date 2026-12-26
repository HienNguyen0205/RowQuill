import { ChevronRight, Feather, Search } from 'lucide-react';
import { useLayoutEffect, useRef, useState, type CSSProperties, type ReactNode } from 'react';
import { ActionRegistry } from './actions';
import { strings } from './strings';

interface Props {
  activeTabId: string;
  actions: ActionRegistry;
  explorer: ReactNode;
  editor: ReactNode;
  results: ReactNode;
  tabs?: ReactNode;
  toolbar?: ReactNode;
  status?: ReactNode;
  context?: ReactNode;
  controls?: ReactNode;
  explorerHidden?: boolean;
}

export function WorkspaceShell(props: Props) {
  const explorer = useRef<HTMLElement>(null);
  const editor = useRef<HTMLElement>(null);
  const results = useRef<HTMLElement>(null);
  const previousFocus = useRef<HTMLElement | null>(null);
  const palette = useRef<HTMLDialogElement>(null);
  const [query, setQuery] = useState('');
  const [paletteOpen, setPaletteOpen] = useState(false);
  const [explorerWidth, setExplorerWidth] = useState(260);
  const [resultsHeight, setResultsHeight] = useState(265);
  const paletteActions = props.actions.list().filter(action =>
    strings[action.labelKey].toLowerCase().includes(query.trim().toLowerCase()));

  function closePalette() {
    setPaletteOpen(false);
    previousFocus.current?.focus();
  }

  function openPalette() {
    previousFocus.current = document.activeElement instanceof HTMLElement ? document.activeElement : null;
    setQuery('');
    setPaletteOpen(true);
  }

  useLayoutEffect(() => {
    if (paletteOpen) palette.current?.querySelector('input')?.focus();
  }, [paletteOpen]);

  useLayoutEffect(() => {
    function keyDown(event: KeyboardEvent) {
      if (event.isComposing || event.keyCode === 229) return;
      if (paletteOpen) {
        if (event.key === 'Escape') { event.preventDefault(); closePalette(); }
        if (event.key === 'Tab' || event.key === 'ArrowDown' || event.key === 'ArrowUp') {
          const targets = [...(palette.current?.querySelectorAll<HTMLElement>('input, button:not(:disabled)') ?? [])];
          if (targets.length) {
            const current = targets.findIndex(target => target === document.activeElement);
            const backward = event.key === 'ArrowUp' || (event.key === 'Tab' && event.shiftKey);
            event.preventDefault();
            event.stopPropagation();
            targets[(current + (backward ? -1 : 1) + targets.length) % targets.length]?.focus();
          }
        }
        return;
      }
      if (document.querySelector('dialog[open]')) return;
      if (event.ctrlKey && event.shiftKey && event.key.toLowerCase() === 'p') {
        event.preventDefault();
        openPalette();
      } else if (event.key === 'F6') {
        const regions = [props.explorerHidden ? null : explorer.current, editor.current, results.current]
          .filter((node): node is HTMLElement => !!node);
        const current = regions.findIndex(node => node.contains(document.activeElement));
        const next = current < 0 ? (event.shiftKey ? regions.length - 1 : 0) :
          (current + (event.shiftKey ? -1 : 1) + regions.length) % regions.length;
        event.preventDefault();
        regions[next]?.focus();
      } else if (props.actions.handleShortcut(event)) {
        event.preventDefault();
        event.stopPropagation();
      }
    }
    window.addEventListener('keydown', keyDown, true);
    return () => window.removeEventListener('keydown', keyDown, true);
  }, [paletteOpen, props.actions, props.explorerHidden]);

  const layout = { '--explorer-width': `${explorerWidth}px`, '--results-height': `${resultsHeight}px` } as CSSProperties;

  return <div className="workspace-shell" style={layout}>
    <header className="topbar">
      <div className="brand"><span className="brand-mark"><Feather size={19} /></span><strong>{strings.brand}</strong><ChevronRight size={14} className="brand-divider" /><span className="workspace-label">{strings.workspace}</span></div>
      <button className="command-button" onClick={openPalette}><Search size={15} /><span>{strings.search}</span><kbd>Ctrl Shift P</kbd></button>
      <div className="topbar-controls">{props.context}{props.controls}</div>
    </header>
    <div className={`work-area${props.explorerHidden ? ' explorer-hidden' : ''}`}>
      <section className="explorer-panel" ref={explorer} tabIndex={-1} aria-label={strings.connections} hidden={props.explorerHidden}>{props.explorer}</section>
      {!props.explorerHidden && <div className="splitter vertical" role="separator" aria-label="Connections width" aria-orientation="vertical" aria-valuemin={200} aria-valuemax={400} aria-valuenow={explorerWidth} tabIndex={0}
        onKeyDown={event => { if (event.key === 'ArrowLeft' || event.key === 'ArrowRight') { event.preventDefault(); setExplorerWidth(width => Math.min(400, Math.max(200, width + (event.key === 'ArrowLeft' ? -12 : 12)))); } }}
        onPointerDown={event => event.currentTarget.setPointerCapture(event.pointerId)} onPointerMove={event => { if (event.currentTarget.hasPointerCapture(event.pointerId)) setExplorerWidth(Math.min(400, Math.max(200, event.clientX))); }} />}
      <main className="console-area">
        {props.tabs}
        {props.toolbar}
        <section className="editor-panel" ref={editor} tabIndex={-1} aria-label={strings.editor} data-active-tab={props.activeTabId}
          onFocus={event => { if (event.target === event.currentTarget) event.currentTarget.querySelector<HTMLTextAreaElement>('.monaco-editor textarea')?.focus(); }}>{props.editor}</section>
        <div className="splitter horizontal" role="separator" aria-label="Results height" aria-orientation="horizontal" aria-valuemin={155} aria-valuemax={480} aria-valuenow={resultsHeight} tabIndex={0}
          onKeyDown={event => { if (event.key === 'ArrowUp' || event.key === 'ArrowDown') { event.preventDefault(); setResultsHeight(height => Math.min(480, Math.max(155, height + (event.key === 'ArrowUp' ? 12 : -12)))); } }}
          onPointerDown={event => event.currentTarget.setPointerCapture(event.pointerId)} onPointerMove={event => { if (event.currentTarget.hasPointerCapture(event.pointerId)) setResultsHeight(Math.min(480, Math.max(155, window.innerHeight - event.clientY - 28))); }} />
        <section className="results-panel" ref={results} tabIndex={-1} aria-label={strings.results}>{props.results}</section>
      </main>
    </div>
    <footer className="statusbar">{props.status}</footer>
    {paletteOpen && <div className="modal-backdrop" onClick={closePalette}>
      <dialog className="palette" aria-modal="true" aria-label={strings.palette} open ref={palette} onClick={event => event.stopPropagation()}>
        <div className="palette-search"><Search size={17} /><input aria-label={strings.search} placeholder={strings.search} value={query} onChange={event => setQuery(event.target.value)} onKeyDown={event => {
          if (event.key === 'Enter') { const action = paletteActions.find(item => item.isEnabled()); if (action) { closePalette(); action.run(); } }
        }} /><kbd>Esc</kbd></div>
        <div className="palette-list">
          {paletteActions.length === 0 && <p>{strings.noCommands}</p>}
          {paletteActions.map(action => <button className="palette-action" type="button" key={action.id} disabled={!action.isEnabled()} onClick={() => { closePalette(); action.run(); }}>
            <span>{strings[action.labelKey]}{!action.isEnabled() && action.disabledReason && <small>{action.disabledReason()}</small>}</span>
            {action.shortcut && <kbd>{action.shortcut}</kbd>}
          </button>)}
        </div>
      </dialog>
    </div>}
  </div>;
}

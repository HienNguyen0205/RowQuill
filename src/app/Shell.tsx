import { Search } from 'lucide-react';
import { useLayoutEffect, useRef, useState, type CSSProperties, type ReactNode } from 'react';
import { ActionRegistry, keyboardShortcut, paletteShortcut, shortcutLabel } from './actions';
import { searchKey, useMessage, useStrings } from './strings';
import { CommandPalette } from './CommandPalette';
import logo from './logo.svg';
import { InkLine, type InkState } from './InkLine';
import type { Environment } from '../ipc/contracts';

interface Dimensions { explorerWidth: number; resultsHeight: number }

interface Props {
  activeTabId: string;
  environment?: Environment;
  ink?: InkState;
  actions: ActionRegistry;
  explorer: ReactNode;
  editor: ReactNode;
  results: ReactNode;
  dataTabs?: ReactNode;
  dataActive?: boolean;
  tabs?: ReactNode;
  toolbar?: ReactNode;
  status?: ReactNode;
  context?: ReactNode;
  controls?: ReactNode;
  onPalette?: () => void;
  explorerHidden?: boolean;
  layout?: Dimensions;
  onLayout?: (dimensions: Partial<Dimensions>) => void;
}

export function WorkspaceShell(props: Props) {
  const strings = useStrings();
  const t = useMessage();
  const explorer = useRef<HTMLElement>(null);
  const editor = useRef<HTMLElement>(null);
  const results = useRef<HTMLElement>(null);
  const data = useRef<HTMLElement>(null);
  const previousFocus = useRef<HTMLElement | null>(null);
  const palette = useRef<HTMLDialogElement>(null);
  const [query, setQuery] = useState('');
  const [paletteOpen, setPaletteOpen] = useState(false);
  const [local, setLocal] = useState<Dimensions>({ explorerWidth: 260, resultsHeight: 265 });
  const { explorerWidth, resultsHeight } = props.layout ?? local;
  function resize(bounds: Partial<Dimensions>) {
    if (props.onLayout) props.onLayout(bounds);
    else setLocal(current => ({ ...current, ...bounds }));
  }
  const paletteActions = props.actions.list().filter(action =>
    searchKey(`${action.label ?? strings[action.labelKey]} ${action.keywords ?? ''}`).includes(searchKey(query.trim())));

  function closePalette() {
    setPaletteOpen(false);
    previousFocus.current?.focus();
  }

  function openPalette() {
    previousFocus.current = document.activeElement instanceof HTMLElement ? document.activeElement : null;
    setQuery('');
    setPaletteOpen(true);
    props.onPalette?.();
  }

  useLayoutEffect(() => {
    if (paletteOpen) palette.current?.querySelector('input')?.focus();
  }, [paletteOpen]);

  useLayoutEffect(() => {
    function keyDown(event: KeyboardEvent) {
      if (event.isComposing || event.keyCode === 229 || event.getModifierState('AltGraph')) return;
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
      if (!event.repeat && keyboardShortcut(event) === paletteShortcut()) {
        event.preventDefault();
        event.stopPropagation();
        openPalette();
      } else if (event.key === 'F6' && !event.ctrlKey && !event.altKey && !event.metaKey) {
        const activeResults = props.dataActive ? data.current?.querySelector<HTMLElement>('.data-tab-panel:not([hidden])') : results.current;
        const inspector = activeResults?.querySelector<HTMLElement>('[data-focus-inspector]');
        const regions = [props.explorerHidden ? null : explorer.current, props.dataActive ? null : editor.current, activeResults, inspector]
          .filter((node): node is HTMLElement => !!node);
        const current = inspector?.contains(document.activeElement) ? regions.length - 1
          : regions.findIndex(node => node.contains(document.activeElement));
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
  }, [paletteOpen, props.actions, props.explorerHidden, props.dataActive]);

  const layout = { '--explorer-width': `${explorerWidth}px`, '--results-height': `${resultsHeight}px` } as CSSProperties;

  return <div className="workspace-shell" data-env={props.environment} style={layout}>
    <header className="topbar">
      <div className="brand"><img className="brand-mark" src={logo} alt="" width={28} height={28} /><strong>{strings.brand}</strong></div>
      <button className="command-button" onClick={openPalette}><Search size={15} /><span>{strings.search}</span><kbd>{shortcutLabel(paletteShortcut())}</kbd></button>
      <div className="topbar-controls">{props.context}{props.controls}</div>
    </header>
    <div className={`work-area${props.explorerHidden ? ' explorer-hidden' : ''}`}>
      <section className="explorer-panel" ref={explorer} tabIndex={-1} aria-label={strings.connections} hidden={props.explorerHidden}
        onFocus={event => { if (event.target === event.currentTarget) event.currentTarget.querySelector<HTMLElement>('[role="treeitem"][tabindex="0"]')?.focus(); }}>{props.explorer}</section>
      {!props.explorerHidden && <div className="splitter vertical" role="separator" aria-label={t('Connections width')} aria-orientation="vertical" aria-valuemin={200} aria-valuemax={400} aria-valuenow={explorerWidth} tabIndex={0}
        onKeyDown={event => { if (event.key === 'ArrowLeft' || event.key === 'ArrowRight') { event.preventDefault(); resize({ explorerWidth: Math.min(400, Math.max(200, explorerWidth + (event.key === 'ArrowLeft' ? -12 : 12))) }); } }}
        onPointerDown={event => event.currentTarget.setPointerCapture(event.pointerId)} onPointerMove={event => { if (event.currentTarget.hasPointerCapture(event.pointerId)) resize({ explorerWidth: Math.min(400, Math.max(200, event.clientX)) }); }} />}
      <main className="console-area">
        {props.tabs}
        {props.toolbar}
        <section ref={data} aria-label={t('Table workspace')} className="table-workspace" hidden={!props.dataActive}>{props.dataTabs}</section>
        <div className="sql-workspace" hidden={props.dataActive}>
        <section className="editor-panel" ref={editor} tabIndex={-1} aria-label={strings.editor} data-active-tab={props.activeTabId}
          onFocus={event => { if (event.target === event.currentTarget) event.currentTarget.querySelector<HTMLTextAreaElement>('.monaco-editor textarea')?.focus(); }}>{props.editor}</section>
        <div className="splitter horizontal" role="separator" aria-label={t('Results height')} aria-orientation="horizontal" aria-valuemin={155} aria-valuemax={480} aria-valuenow={resultsHeight} tabIndex={0}
          onKeyDown={event => { if (event.key === 'ArrowUp' || event.key === 'ArrowDown') { event.preventDefault(); resize({ resultsHeight: Math.min(480, Math.max(155, resultsHeight + (event.key === 'ArrowUp' ? 12 : -12))) }); } }}
          onPointerDown={event => event.currentTarget.setPointerCapture(event.pointerId)} onPointerMove={event => { if (event.currentTarget.hasPointerCapture(event.pointerId)) resize({ resultsHeight: Math.min(480, Math.max(155, window.innerHeight - event.clientY - 28)) }); }}><InkLine state={props.ink ?? 'idle'} /></div>
        <section className="results-panel" ref={results} tabIndex={-1} aria-label={strings.results}
          onFocus={event => { if (event.target === event.currentTarget) event.currentTarget.querySelector<HTMLElement>('[role="grid"]')?.focus(); }}>{props.results}</section>
        </div>
      </main>
    </div>
    <footer className="statusbar">{props.status}</footer>
    {paletteOpen && <CommandPalette query={query} setQuery={setQuery} actions={paletteActions} close={closePalette} dialog={palette} />}
  </div>;
}

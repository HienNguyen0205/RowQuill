import { createRoot } from 'react-dom/client';
import { App } from './app/App';
import './app/theme.css';

document.addEventListener('contextmenu', event => {
  if (event.target instanceof Element && (event.target.closest('input, textarea') ||
      event.target instanceof HTMLElement && event.target.isContentEditable)) return;
  if (!window.getSelection()?.toString()) event.preventDefault();
});

createRoot(document.getElementById('root')!).render(<App />);

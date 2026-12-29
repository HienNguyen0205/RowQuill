import { useEffect, useRef, type ReactNode } from 'react';

export function Menu({ label, title, className, children }: {
  label: ReactNode;
  title?: string;
  className?: string;
  children: ReactNode;
}) {
  const ref = useRef<HTMLDetailsElement>(null);
  const summary = useRef<HTMLElement>(null);

  useEffect(() => {
    function dismiss(event: PointerEvent) {
      const menu = ref.current;
      if (menu?.open && event.target instanceof Node && !menu.contains(event.target)) menu.open = false;
    }
    document.addEventListener('pointerdown', dismiss);
    return () => document.removeEventListener('pointerdown', dismiss);
  }, []);

  function close() {
    summary.current?.focus();
    if (ref.current) ref.current.open = false;
  }

  return <details ref={ref} className={['sql-tools-menu', className].filter(Boolean).join(' ')}
    onKeyDown={event => {
      if (event.key !== 'Escape' || !event.currentTarget.open) return;
      event.preventDefault();
      event.stopPropagation();
      close();
    }}>
    <summary ref={summary} aria-label={title} title={title}>{label}</summary>
    <div className="sql-tools-popover" onClickCapture={event => {
      const button = event.target instanceof Element ? event.target.closest('button') : null;
      if (button && !button.disabled) close();
    }}>{children}</div>
  </details>;
}

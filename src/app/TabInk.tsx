import { useLayoutEffect, useRef } from 'react';

export function TabInk({ activeId }: { activeId: string }) {
  const indicator = useRef<HTMLSpanElement>(null);
  const previous = useRef<string | undefined>(undefined);

  useLayoutEffect(() => {
    const node = indicator.current;
    const from = previous.current ? document.getElementById(`tab-${previous.current}`)?.parentElement : null;
    previous.current = activeId;
    if (!node || !from || node.offsetWidth === 0 || window.matchMedia?.('(prefers-reduced-motion: reduce)').matches) return;
    node.removeAttribute('data-slide');
    const target = node.getBoundingClientRect();
    const origin = from.getBoundingClientRect();
    node.style.setProperty('--tab-offset', `${origin.left - target.left}px`);
    node.style.setProperty('--tab-scale', String(origin.width / target.width));
    node.setAttribute('data-slide', '');
  }, [activeId]);

  useLayoutEffect(() => {
    const media = window.matchMedia?.('(prefers-reduced-motion: reduce)');
    const reset = () => indicator.current?.removeAttribute('data-slide');
    media?.addEventListener('change', reset);
    return () => media?.removeEventListener('change', reset);
  }, []);

  return <span className="tab-ink" ref={indicator} aria-hidden="true"
    onAnimationEnd={event => event.currentTarget.removeAttribute('data-slide')} />;
}

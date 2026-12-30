import { fireEvent, render, screen } from '@testing-library/react';
import { expect, it, vi } from 'vitest';
import { Menu } from './Menu';

it.each(['select', 'Escape', 'outside'])('dismisses a menu via %s', via => {
  const run = vi.fn();
  const { container } = render(<><Menu label="Tools"><button onClick={run}>Git workspace</button></Menu><p>Outside</p></>);
  const menu = container.querySelector('details')!;
  const summary = menu.querySelector('summary')!;
  menu.open = true;
  const action = screen.getByRole('button', { name: 'Git workspace' });
  action.focus();
  if (via === 'select') fireEvent.click(action);
  else if (via === 'Escape') fireEvent.keyDown(action, { key: 'Escape' });
  else fireEvent.pointerDown(screen.getByText('Outside'));
  expect(menu.open).toBe(false);
  expect(run).toHaveBeenCalledTimes(via === 'select' ? 1 : 0);
  expect(document.activeElement === summary).toBe(via !== 'outside');
});

import { fireEvent, render, screen } from '@testing-library/react';
import { expect, it, vi } from 'vitest';
import fixture from '../../../tests/fixtures/ipc/query-events.json';
import type { QueryEvent } from '../../ipc/contracts';
import { ResultsPreview } from './ResultsPreview';
import { emptyResult, updateResult } from './results';

it('renders duplicate columns, exact large integers, nulls and server messages', () => {
  const result = (fixture as QueryEvent[]).reduce(updateResult, emptyResult);
  const width = vi.spyOn(Element.prototype, 'clientWidth', 'get').mockReturnValue(800);
  const height = vi.spyOn(Element.prototype, 'clientHeight', 'get').mockReturnValue(280);
  try {
    render(<ResultsPreview result={result} source="Local / postgres" />);
    expect(screen.getAllByRole('columnheader', { name: 'value' })).toHaveLength(2);
    expect(screen.getByText('9223372036854775807')).toBeTruthy();
    expect(screen.getByText('NULL')).toBeTruthy();
    fireEvent.click(screen.getByRole('button', { name: 'Messages' }));
    expect(screen.getByText('fixture notice')).toBeTruthy();
  } finally { width.mockRestore(); height.mockRestore(); }
});

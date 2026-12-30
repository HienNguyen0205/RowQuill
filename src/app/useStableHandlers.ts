import { useLayoutEffect, useRef, useState } from 'react';

export function useStableHandlers<T extends Record<string, (...args: never[]) => unknown>>(handlers: T): T {
  const latest = useRef(handlers);
  useLayoutEffect(() => { latest.current = handlers; }, [handlers]);
  const [stable] = useState(() => Object.fromEntries(
    Object.keys(handlers).map(key => [key, (...args: never[]) => latest.current[key](...args)]),
  ) as T);
  return stable;
}

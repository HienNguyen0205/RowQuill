import { useEffect, useRef, useState } from 'react';
import * as ipc from '../../ipc/client';
import { errorMessage, type GridPreferences } from '../../ipc/contracts';

const empty: GridPreferences = { favorites: [], pins: [] };

export function useGridPreferences(epoch: number, notify: (message: string) => void) {
  const [preferences, setPreferences] = useState(empty);
  const queue = useRef<Promise<void>>(Promise.resolve());

  function change(operation: () => Promise<GridPreferences>) {
    queue.current = queue.current.then(async () => {
      setPreferences(await operation());
    }).catch(error => notify(errorMessage(error)));
  }

  useEffect(() => {
    if (ipc.desktopAvailable) change(ipc.gridPreferences);
  }, [epoch]);

  return { preferences, change };
}

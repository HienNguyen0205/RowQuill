import { useEffect, useState } from 'react';
import * as ipc from '../../ipc/client';
import { errorMessage, type ObjectDetails as Details, type ObjectRef } from '../../ipc/contracts';
import { TableDialog } from '../table/EditDiff';
import { qualifiedName } from './objectSearch';

export function ObjectDetails({ object, close, follow }: { object: ObjectRef; close: () => void; follow: (object: ObjectRef) => void }) {
  const [details, setDetails] = useState<Details>();
  const [error, setError] = useState('');
  const [loading, setLoading] = useState(true);
  const [revision, setRevision] = useState(0);
  useEffect(() => {
    let current = true;
    setError(''); setDetails(undefined); setLoading(true);
    void ipc.getObjectDetails(object).then(value => { if (current) setDetails(value); }).catch(issue => { if (current) setError(errorMessage(issue)); })
      .finally(() => { if (current) setLoading(false); });
    return () => { current = false; };
  }, [object, revision]);
  const copy = (text: string) => { void navigator.clipboard.writeText(text).catch(issue => setError(errorMessage(issue))); };
  return <TableDialog title="Object definition" description={qualifiedName(object)} onClose={close}>
    <div className="table-dialog-content">
      {error && <p className="notice-error" role="alert">{error}</p>}{loading && <p role="status">Loading schema definition…</p>}
      {details && <>{details.reconstructed && <p className="notice-warning">Reconstructed from PostgreSQL catalog</p>}
        <pre className="plan-sql" tabIndex={0}>{details.ddl}</pre>
        {!!details.foreignKeys.length && <><h3>Foreign keys</h3><ul className="schema-links">{details.foreignKeys.map(key => <li key={key.name}>
          <button className="quiet-button" onClick={() => follow(key.target)}>{key.name} → {qualifiedName(key.target)}</button>
        </li>)}</ul></>}
      </>}
    </div>
    <footer className="dialog-footer"><button className="quiet-button" disabled={loading} onClick={() => setRevision(value => value + 1)}>Refresh</button><div>
      <button className="quiet-button" onClick={() => copy(qualifiedName(object))}>Copy identity</button>
      <button className="primary-button" disabled={!details} onClick={() => details && copy(details.ddl)}>Copy DDL</button>
    </div></footer>
  </TableDialog>;
}

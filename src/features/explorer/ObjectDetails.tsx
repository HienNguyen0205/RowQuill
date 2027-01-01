import { useEffect, useState } from 'react';
import { useMessage } from '../../app/strings';
import * as ipc from '../../ipc/client';
import { errorMessage, type Engine, type ObjectDetails as Details, type ObjectRef } from '../../ipc/contracts';
import { TableDialog } from '../table/EditDiff';
import { qualifiedName } from './objectSearch';

export function ObjectDetails({ object, close, follow, onDebug, engine = 'postgres' }: { object: ObjectRef; close: () => void; follow: (object: ObjectRef) => void; onDebug?: (object: ObjectRef) => void; engine?: Engine }) {
  const t = useMessage();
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
  return <TableDialog title="Object definition" description={qualifiedName(object, engine)} onClose={close}>
    <div className="table-dialog-content">
      {error && <p className="notice-error" role="alert">{error}</p>}{loading && <p role="status">{t('Loading schema definition…')}</p>}
      {details && <>{details.reconstructed && <p className="notice-warning">{t('Reconstructed from PostgreSQL catalog')}</p>}
        <pre className="plan-sql" tabIndex={0}>{details.ddl}</pre>
        {!!details.foreignKeys.length && <><h3>{t('Foreign keys')}</h3><ul className="schema-links">{details.foreignKeys.map(key => <li key={key.name}>
          <button className="quiet-button" onClick={() => follow(key.target)}>{key.name} → {qualifiedName(key.target, engine)}</button>
        </li>)}</ul></>}
      </>}
    </div>
    <footer className="dialog-footer"><button className="quiet-button" disabled={loading} onClick={() => setRevision(value => value + 1)}>{t('Refresh')}</button><div>
      {engine === 'postgres' && object.kind === 'function' && onDebug && <button className="quiet-button" onClick={() => onDebug(object)}>{t('Debug PL/pgSQL')}</button>}
      <button className="quiet-button" onClick={() => copy(qualifiedName(object, engine))}>{t('Copy identity')}</button>
      <button className="primary-button" disabled={!details} onClick={() => details && copy(details.ddl)}>{t('Copy DDL')}</button>
    </div></footer>
  </TableDialog>;
}

import { useState } from 'react';
import { useMessage } from '../../app/strings';
import type { SqlDiagnostic, SqlFix, SqlInspection } from '../../ipc/contracts';

export function SqlProblems({ report, enabled, large, cursor, error, onToggle, onJump, onFix }: {
  report?: SqlInspection; enabled: boolean; large: boolean; cursor: number; error: string;
  onToggle: (enabled: boolean) => void; onJump: (start: number, end: number) => void; onFix: (fix: SqlFix) => void;
}) {
  const t = useMessage();
  const [severity, setSeverity] = useState('');
  const [code, setCode] = useState('');
  const [statement, setStatement] = useState('');
  const issues = report?.issues ?? [];
  const matches = issues.filter(issue => (!severity || issue.severity === severity) && (!code || issue.code === code) && (!statement || `${issue.statement}` === statement));
  const labels = { error: t('Error'), warning: t('Warning'), info: t('Information') };
  const jump = (issue: SqlDiagnostic) => onJump(issue.startUtf16, issue.endUtf16);
  const next = matches.find(issue => issue.startUtf16 > cursor) ?? matches[0];
  return <section className="sql-analysis-panel" aria-label={t('Problems')}>
    <div className="sql-analysis-controls">
      <label><input type="checkbox" checked={enabled} onChange={event => onToggle(event.currentTarget.checked)} />{t('Live SQL lint')}</label>
      <select aria-label={t('Severity')} value={severity} onChange={event => setSeverity(event.currentTarget.value)}>
        <option value="">{t('All severities')}</option>{Object.entries(labels).map(([value, text]) => <option key={value} value={value}>{text}</option>)}
      </select>
      <select aria-label={t('Problem code')} value={code} onChange={event => setCode(event.currentTarget.value)}>
        <option value="">{t('All problem codes')}</option>{[...new Set(issues.map(issue => issue.code))].map(value => <option key={value}>{value}</option>)}
      </select>
      <select aria-label={t('Statement')} value={statement} onChange={event => setStatement(event.currentTarget.value)}>
        <option value="">{t('All statements')}</option>{[...new Set(issues.map(issue => issue.statement))].map(value => <option key={value}>{value}</option>)}
      </select>
      <button type="button" className="quiet-button" disabled={!next} onClick={() => jump(next)}>{t('Next problem')}</button>
    </div>
    {error && <p role="alert">{error}</p>}
    {large && <p role="status">{t('Use Inspect SQL to check the current statement in large files.')}</p>}
    {enabled && !large && !report && !error && <p role="status">{t('Analyzing SQL…')}</p>}
    {report?.partial && <p role="status">{t('Some checks are unavailable for this dialect, SQL scope, or database permissions.')}</p>}
    {report && !matches.length && <p role="status">{t('No matching SQL problems.')}</p>}
    <ul className="sql-problem-list">{matches.map(issue => <li key={`${issue.code}:${issue.startUtf16}:${issue.endUtf16}`}>
      <button className="quiet-button sql-problem-nav" onClick={() => jump(issue)}><small>{labels[issue.severity]} · {issue.code} · {issue.statement}</small><span>{t(issue.message)}</span></button>
      {issue.fixes.map(fix => <button className="quiet-button" key={fix.label} onClick={() => onFix(fix)}>{t(fix.label)}</button>)}
    </li>)}</ul>
  </section>;
}

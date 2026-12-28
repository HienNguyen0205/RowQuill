import { Clipboard, ExternalLink, LoaderCircle, ShieldCheck } from 'lucide-react';
import { useEffect, useRef, useState } from 'react';
import { useMessage } from '../../app/strings';
import * as ipc from '../../ipc/client';
import { errorMessage, type ConnectionProfile, type EntraPrompt, type EntraResult } from '../../ipc/contracts';

const verificationUrl = 'https://microsoft.com/devicelogin';

export function useEntraSignIn() {
  const attempt = useRef<string | undefined>(undefined);
  const [flow, setFlow] = useState<{ id: string; prompt?: EntraPrompt }>();
  const [verified, setVerified] = useState<{ id: string; result: EntraResult }>();
  const [error, setError] = useState('');
  const [status, setStatus] = useState('');
  const [revision, setRevision] = useState(0);

  useEffect(() => () => {
    const id = attempt.current;
    attempt.current = undefined;
    if (id) void ipc.cancelEntraSignIn(id).catch(() => {});
  }, []);

  function discard() {
    const id = attempt.current;
    attempt.current = undefined;
    setFlow(undefined);
    setVerified(undefined);
    setError('');
    setStatus('');
    if (id) void ipc.cancelEntraSignIn(id).catch(() => {});
  }

  function cancel() {
    discard();
    setStatus('Microsoft Entra sign-in was cancelled.');
    setRevision(current => current + 1);
  }

  async function start(profile: ConnectionProfile, remember: boolean) {
    discard();
    const id = crypto.randomUUID();
    attempt.current = id;
    setFlow({ id });
    try {
      const prompt = await ipc.beginEntraSignIn(profile, id, remember);
      if (attempt.current !== id) { void ipc.cancelEntraSignIn(id).catch(() => {}); return; }
      const verifying = ipc.finishEntraSignIn(id);
      setFlow({ id, prompt });
      const result = await verifying;
      if (attempt.current === id) setVerified({ id, result });
    } catch (issue) {
      if (attempt.current === id) {
        attempt.current = undefined;
        setError(errorMessage(issue));
        setRevision(current => current + 1);
      }
    } finally {
      if (attempt.current === id || !attempt.current) setFlow(undefined);
    }
  }

  async function open() {
    if (!flow?.prompt) return;
    try { await ipc.openEntraVerification(flow.id); }
    catch (issue) { if (attempt.current === flow.id) setError(errorMessage(issue)); }
  }

  async function copy() {
    if (!flow?.prompt) return;
    try { await navigator.clipboard.writeText(flow.prompt.userCode); if (attempt.current === flow.id) setStatus('Sign-in code copied.'); }
    catch (issue) { if (attempt.current === flow.id) setError(errorMessage(issue)); }
  }

  return { flow, verified, error, status, revision, start, discard, cancel, open, copy, setStatus };
}

export function EntraSignIn({ login, disabled, required, canRemember, remember, setRemember, onStart, onForget, onRemove, credentialHint }: {
  login: ReturnType<typeof useEntraSignIn>; disabled: boolean; required: boolean; canRemember: boolean; remember: boolean;
  setRemember: (value: boolean) => void; onStart: () => void; onForget?: () => void; onRemove?: () => void; credentialHint: string;
}) {
  const t = useMessage();
  const browser = useRef<HTMLButtonElement>(null);
  const start = useRef<HTMLButtonElement>(null);
  const cancel = useRef<HTMLButtonElement>(null);
  const prompt = login.flow?.prompt;
  const preparing = !!login.flow && !prompt;
  useEffect(() => {
    if (preparing) cancel.current?.focus();
    else if (prompt) browser.current?.focus();
    else if (login.revision) start.current?.focus();
  }, [preparing, prompt, login.revision]);
  return <section className="entra-sign-in" aria-label={t('Microsoft Entra sign-in')}>
    {login.flow ? <>
      <div role="status" className="entra-progress"><LoaderCircle size={16} className="spin" />
        {t(prompt ? 'Waiting for Microsoft sign-in and database verification…' : 'Requesting a sign-in code…')}</div>
      {prompt && <>
        <p>{t('Enter this code on the Microsoft sign-in page for this connection.')}</p>
        <div className="entra-code"><code tabIndex={0} aria-label={t('Sign-in code')}>{prompt.userCode}</code>
          <button type="button" className="quiet-button" onClick={() => void login.copy()}><Clipboard size={15} />{t('Copy code')}</button></div>
        <div className="entra-actions"><button ref={browser} type="button" className="primary-button" onClick={() => void login.open()}><ExternalLink size={15} />{t('Open Microsoft sign-in')}</button>
          <span className="entra-url">{verificationUrl}</span></div>
        <small className="entra-url">{t('Code valid for up to {minutes} minutes.').replace('{minutes}', String(Math.ceil(prompt.expiresIn / 60)))}</small>
      </>}
      <button ref={cancel} type="button" className="quiet-button" onClick={login.cancel}>{t('Cancel sign-in')}</button>
    </> : <>
      {canRemember ? <label className="check-field entra-remember"><input disabled={disabled} type="checkbox" checked={remember}
        onChange={event => { login.discard(); setRemember(event.target.checked); }} /> {t('Stay signed in on this device')} <small>{credentialHint}</small></label>
        : <small className="entra-url">{t('Entra sign-in is kept for this app session.')}</small>}
      <div className="entra-actions">
        <button ref={start} type="button" disabled={disabled} className="quiet-button" onClick={onStart}><ShieldCheck size={15} />{t(login.verified ? 'Sign in again' : 'Sign in and test')}</button>
        {onForget && <button type="button" disabled={disabled} className="quiet-button" onClick={onForget}>{t('Clear saved sign-in')}</button>}
        {onRemove && <button type="button" disabled={disabled} className="quiet-button notice-error" onClick={onRemove}>{t('Remove connection…')}</button>}
      </div>
      {login.verified && <p role="status" className="notice-success">{t('Sign-in verified. Save the connection to use it in the workspace.')}</p>}
      {required && <small className="entra-url">{t('Sign in and test to save this connection.')}</small>}
      {login.verified && remember && !login.verified.result.canRemember && <p className="notice-warning">{t('Microsoft did not issue a refresh token. This sign-in lasts for this app session.')}</p>}
    </>}
    {login.error && <p role="alert" className="notice-error">{login.error}</p>}
    {login.status && <p role="status">{t(login.status)}</p>}
  </section>;
}

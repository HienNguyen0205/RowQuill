import { useEffect, useRef, useState } from 'react';
import { analysisSnapshot } from './analysisData';
import { runAnalysis, type AnalysisJob, type AnalysisReply, type AnalysisRequest, type AnalysisResult } from './analysisJob';
import type { VisibleSlice } from './gridModel';
import { pivotColumns, type PivotResult } from './pivot';
import type { ColumnProfile } from './profile';

type Status<Result> = { status: 'ready'; result: Result } | { status: 'pending' | 'cancelled' | 'failed' };
type Controls = { cancel: () => void; restart: () => void };

export function useAnalysis(slice: VisibleSlice, job: Extract<AnalysisJob, { kind: 'pivot' }>): Status<PivotResult> & Controls;
export function useAnalysis(slice: VisibleSlice, job: Extract<AnalysisJob, { kind: 'profile' }>): Status<ColumnProfile> & Controls;
export function useAnalysis(slice: VisibleSlice, job: AnalysisJob): Status<AnalysisResult> & Controls {
  const [attempt, setAttempt] = useState(0);
  const [outcome, setOutcome] = useState<{ slice: VisibleSlice; job: AnalysisJob; attempt: number; state: Status<AnalysisResult> }>();
  const status = outcome?.slice === slice && outcome.job === job && outcome.attempt === attempt ? outcome.state : { status: 'pending' } as const;
  const nextId = useRef(0);
  const stop = useRef<() => void>(undefined);

  useEffect(() => {
    const id = ++nextId.current;
    let current = true;
    let worker: Worker | undefined;
    const update = (state: Status<AnalysisResult>) => {
      if (current) setOutcome({ slice, job, attempt, state });
      worker?.terminate();
    };
    const schedule = window.setTimeout(() => {
      try {
        const columns = job.kind === 'pivot' ? pivotColumns(job.spec) : [job.column];
        const request: AnalysisRequest = { id, job, snapshot: analysisSnapshot(slice, columns) };
        if (typeof Worker === 'undefined') {
          update({ status: 'ready', result: runAnalysis(request) });
          return;
        }
        worker = new Worker(new URL('./analysis.worker.ts', import.meta.url), { type: 'module' });
        worker.onmessage = ({ data }: MessageEvent<AnalysisReply>) => {
          if (data.id === id) update('result' in data ? { status: 'ready', result: data.result } : { status: 'failed' });
        };
        worker.onerror = () => update({ status: 'failed' });
        worker.postMessage(request);
      } catch {
        update({ status: 'failed' });
      }
    }, 0);
    const cancel = () => {
      current = false;
      window.clearTimeout(schedule);
      worker?.terminate();
    };
    stop.current = cancel;
    return cancel;
  }, [slice, job, attempt]);

  return { ...status,
    cancel: () => { stop.current?.(); setOutcome({ slice, job, attempt, state: { status: 'cancelled' } }); },
    restart: () => setAttempt(value => value + 1),
  };
}

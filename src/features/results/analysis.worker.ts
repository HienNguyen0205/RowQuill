import { runAnalysis, type AnalysisReply, type AnalysisRequest } from './analysisJob';

self.onmessage = ({ data }: MessageEvent<AnalysisRequest>) => {
  let reply: AnalysisReply;
  try {
    reply = { id: data.id, result: runAnalysis(data) };
  } catch {
    reply = { id: data.id, failed: true };
  }
  self.postMessage(reply);
};

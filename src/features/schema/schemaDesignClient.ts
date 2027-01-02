import { invoke } from '@tauri-apps/api/core';
import type { ObjectRef } from '../../ipc/contracts';
import type { DiagramImage } from './diagramExport';
import type { Positions } from './diagramLayout';
import type { QueryDraft, SelectModel } from './queryDesign';

export const diagramLayout = (scope: ObjectRef, change?: Positions) => invoke<Positions>('access_diagram_layout', { scope, change });
export const exportDiagramImage = (image: DiagramImage) => invoke<boolean>('export_diagram', { image });
export const queryDesign = (scope: ObjectRef, change?: SelectModel) => invoke<SelectModel | null>('access_query_design', { scope, change });
export const buildQueryDraft = (scope: ObjectRef, model: SelectModel, values: Record<number, string>) => invoke<QueryDraft>('build_query_draft', { scope, model, values });

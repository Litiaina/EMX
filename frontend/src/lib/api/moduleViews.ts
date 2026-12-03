import {apiFile,apiJson,jsonRequest} from './client';
export type ModuleViewKind='records'|'board'|'cards'|'overview'|'documents'|'ledger'|'inventory'|'form'|'queue'|'plan'|'profiles';
export interface ModuleView {id:string;name:string;kind:ModuleViewKind;title_field:string;fields:string[];summary_fields:string[];description:string;plan?:PlanLayout}
export interface RecordSection {name:string;fields:string[]}
export interface ModuleLayout {default_view:string;views:ModuleView[];sections:RecordSection[]}
export interface ModuleWorkspaceConfiguration {revision:number;layout:ModuleLayout}
const base=(module:string)=>`/mx/v1/modules/${encodeURIComponent(module)}/workspace`;
export const loadModuleWorkspace=(module:string,signal?:AbortSignal)=>apiJson<ModuleWorkspaceConfiguration>(base(module),{signal});
export const saveModuleWorkspace=(module:string,revision:number,layout:ModuleLayout)=>apiJson<ModuleWorkspaceConfiguration>(base(module),jsonRequest('PUT',{revision,layout}));


export type PlanPoint = [number, number];
export interface PlanImage { item_uid: string; version_uid: string }
export interface PlanArea { location_uid: string; label: string; group?: string; points: PlanPoint[] }
export interface PlanLayout {
  image: PlanImage | null;
  source_module_uid: string;
  relationship_field: string;
  title_field: string;
  search_fields: string[];
  detail_fields: string[];
  areas: PlanArea[];
  status_field?: string;
  active_statuses?: string[];
  status_order?: string[];
}
export interface PlanMatch {
  record_uid: string;
  area_uid: string;
  title: string;
  status: string | null;
  details: Record<string, import('./domain').JsonValue>;
  files?: {id:string;file_name:string}[] | null;
}
interface PlanCursor { after_record: string; after_area: string }
export interface PlanSummary { total:number; active:number; counts:{status:string|null;count:number}[] }
export interface PlanMatches {
  module_uid: string;
  items: PlanMatch[];
  detail_fields: import('./domain').FieldDefinition[];
  next: PlanCursor | null;
  status_field: import('./domain').FieldDefinition | null;
  summary: PlanSummary;
  overview?: { name:string; summary:PlanSummary; areas:{area_uid:string;label:string;summary:PlanSummary}[] }[] | null;
}
const planPath = (module: string, view: string) => `${base(module)}/plan/${encodeURIComponent(view)}`;
export const loadPlanImage = (module: string, view: string, version: string, signal?: AbortSignal) =>
  apiFile(`${planPath(module, view)}/image/${encodeURIComponent(version)}`, { signal, timeoutMs: 30_000 });
export function searchPlan(module: string, view: string, q: string, area: string, next: PlanCursor | null, signal: AbortSignal, documents=false) {
  const params = new URLSearchParams({ q, ...(area ? { area } : {}), ...(documents ? {documents:'true'} : !q && !area ? {overview:'true'} : {}), ...next });
  return apiJson<PlanMatches>(`${planPath(module, view)}/records?${params}`, { signal });
}

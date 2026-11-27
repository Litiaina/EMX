import {apiJson,jsonRequest} from './client';

export interface ModuleNotificationPolicy {
  direct_replies: boolean;
  reply_creator: boolean;
  reply_assignee: boolean;
  assignment: boolean;
  decision_creator: boolean;
  status_field?: string;
  status_creator?: boolean;
  status_assignee?: boolean;
  review_recipients: 'assigned'|'eligible'|'off';
}
export interface NotificationPolicyState {revision:number; policy:ModuleNotificationPolicy}
export interface RecordPerson {uid:string; name:string}
export interface RecordAssignment {revision:number; person:RecordPerson|null}
export interface RecordReply {
  uid:string; sequence:number; author_name:string|null; body:string; created_at:number;
  parent_uid:string|null; parent_name:string|null; mention_name:string|null;
}
export interface RecordDiscussionState {
  replies:RecordReply[]; has_more:boolean; anchored:boolean; assignment:RecordAssignment; editable:boolean;
}
export interface RecordReplyRequest {operation_uid:string; body:string; reply_to:string|null; mention_uid:string|null}

const modulePath = (module:string) => `/mx/v1/modules/${encodeURIComponent(module)}`;
const discussionPath = (module:string, record:string) => `${modulePath(module)}/records/${encodeURIComponent(record)}/discussion`;

export const loadModuleNotificationPolicy = (module:string,signal?:AbortSignal) =>
  apiJson<NotificationPolicyState>(`${modulePath(module)}/notification-policy`, {signal});
export const saveModuleNotificationPolicy = (module:string,state:NotificationPolicyState) =>
  apiJson<NotificationPolicyState>(`${modulePath(module)}/notification-policy`, jsonRequest('PUT',state));
export function loadRecordDiscussion(module:string,record:string,from:{before?:number;focus?:string},signal?:AbortSignal) {
  const params = new URLSearchParams();
  if (from.before) params.set('before',String(from.before));
  if (from.focus) params.set('focus',from.focus);
  return apiJson<RecordDiscussionState>(`${discussionPath(module,record)}?${params}`, {signal});
}
export function findRecordPeople(module:string, record:string, search:string, editable:boolean,signal?:AbortSignal) {
  const params = new URLSearchParams({q:search,editable:String(editable)});
  return apiJson<{people:RecordPerson[]}>(`${discussionPath(module,record)}/people?${params}`, {signal});
}
export const postRecordReply = (module:string,record:string,request:RecordReplyRequest) =>
  apiJson<{uid:string;replayed:boolean}>(discussionPath(module,record), {...jsonRequest('POST',request),retrySafe:true,maxAttempts:2});
export const saveRecordAssignment = (module:string,record:string,revision:number,assignee_uid:string|null) =>
  apiJson<RecordAssignment>(`${discussionPath(module,record)}/assignment`, jsonRequest('PUT',{revision,assignee_uid}));

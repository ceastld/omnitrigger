import type {ActionContext} from './sdk/node-api';
export interface SelectionSearchInput {
  profile:string;
  sessionId:string;
  windowId:number;
  timeoutMs?:number;
  uriMode?:'legacy-v2'|'iri-v3';
}
export type NodeSelectionContext=Omit<ActionContext,'input'> & {input:SelectionSearchInput};
export type ScriptSelectionContext=Omit<ScriptContext,'input'> & {input:SelectionSearchInput};
export type SelectionSearchResult = {
  status:string;
  searchSubmitted:boolean|'unknown';
  selectionState:'empty'|'text';
  queryUtf16Units:number;
  truncated:boolean;
  workflow:Record<string,any>;
};

export type RecentSelectionSearchInput=Omit<SelectionSearchInput,'sessionId'|'windowId'>;
export type NodeRecentSelectionContext=Omit<ActionContext,'input'> & {input:RecentSelectionSearchInput};

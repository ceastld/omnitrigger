import nodeEntry from './selection-node.mjs';
import {main as scriptEntry} from './selection-script.mjs';
import type {ActionContext} from './sdk/node-api';
import type {SelectionSearchInput,SelectionSearchResult} from './selection-input';
declare const node:ActionContext;
declare const sync:ScriptContext;
const route:SelectionSearchInput={profile:'synthetic-profile',sessionId:'synthetic-session',windowId:4,uriMode:'iri-v3'};
const promise:Promise<SelectionSearchResult>=nodeEntry(node);
const value:SelectionSearchResult=scriptEntry(sync);
// @ts-expect-error Node结果需要await。
const wrong:SelectionSearchResult=nodeEntry(node);
// @ts-expect-error 同步结果不是Promise。
const wrongSync:Promise<SelectionSearchResult>=scriptEntry(sync);
// @ts-expect-error 明确窗口不接受HWND字符串。
const wrongWindow:SelectionSearchInput={...route,windowId:'123'};
// @ts-expect-error 不猜编码策略。
const wrongMode:SelectionSearchInput={...route,uriMode:'auto'};
// @ts-expect-error 只读选区入口不接收调用文本。
const wrongText:SelectionSearchInput={...route,text:'bypass'};
// @ts-expect-error 不接收猜测的OS窗口。
const wrongOs:SelectionSearchInput={...route,osTarget:{window_handle:'1'}};
void promise;void value;void wrong;void wrongSync;void wrongWindow;void wrongMode;void wrongText;void wrongOs;

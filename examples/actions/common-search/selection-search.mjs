import {resolveRecentWindow,fixedWindowBrowser,routeInput} from './recent-window-route.mjs';
import {searchUrl} from './source-search-url.mjs';
import {runWorkflow,runDefaultTabSync} from './browser-workflows.mjs';
/** @typedef {import('./sdk/node-api').ActionContext} NodeContext */
/** @typedef {ScriptContext} SyncContext */
/** @typedef {import('./selection-input.js').SelectionSearchResult} Result */
/** @param {string} code @param {string} [method] @returns {Error & {code:string,method:string,effectState:string}} */
function fault(code,method='script.selectionSearch'){
  return Object.assign(new Error('搜索当前选区未获确认；请检查错误代码。'),{code,method,effectState:'not_started'});
}
/** @param {unknown} value @returns {value is number} */
function id(value){return typeof value==='number'&&Number.isSafeInteger(value)&&value>=0&&value<=2147483647;}
/** @param {unknown} value @returns {value is string} */
function identityText(value){
  if(typeof value!=='string'||!value.length||value.length>128||value.trim()!==value||/[\u0000-\u001f\u007f]/.test(value))return false;
  try{encodeURIComponent(value);return true;}catch{return false;}
}
/** @param {unknown} raw */
function inputSnapshot(raw){
  if(!raw||typeof raw!=='object'||Array.isArray(raw)||Reflect.ownKeys(raw).some(k=>typeof k!=='string'||!['profile','sessionId','windowId','timeoutMs','uriMode'].includes(k)))throw fault('invalid_input','script.parameters');
  const value=/** @type {Record<string,unknown>} */(raw);
  const {profile,sessionId,windowId,uriMode}=value;
  const timeoutMs=value.timeoutMs===undefined?10000:value.timeoutMs;
  if(!identityText(profile)||!identityText(sessionId)||!id(windowId)||typeof timeoutMs!=='number'||!Number.isInteger(timeoutMs)||timeoutMs<1||timeoutMs>60000||uriMode!==undefined&&uriMode!=='legacy-v2'&&uriMode!=='iri-v3')throw fault('invalid_input','script.parameters');
  return Object.freeze({profile,sessionId,windowId,timeoutMs,...(uriMode===undefined?{}:{uriMode})});
}
/** @param {unknown} raw */
function recentInputSnapshot(raw){
  if(!raw||typeof raw!=='object'||Array.isArray(raw)||Reflect.ownKeys(raw).some(k=>typeof k!=='string'||!['profile','timeoutMs','uriMode'].includes(k)))throw fault('invalid_input','script.parameters');
  const value=/** @type {any} */(raw),{uriMode}=value;
  const route=routeInput({profile:value.profile,timeoutMs:value.timeoutMs});
  if(uriMode!==undefined&&uriMode!=='legacy-v2'&&uriMode!=='iri-v3')throw fault('invalid_input','script.parameters');
  return Object.freeze({...route,...(uriMode===undefined?{}:{uriMode})});
}
/** @param {NodeContext|SyncContext} ctx */
function check(ctx){if('signal' in ctx&&ctx.signal?.aborted)throw fault('cancelled');}
/** @param {unknown} profiles @param {ReturnType<typeof inputSnapshot>} input */
function profileSession(profiles,input){
  if(!Array.isArray(profiles))throw fault('invalid_response','browser.profiles');
  const selected=profiles.filter(p=>p?.browser_instance_id===input.profile);
  if(selected.length!==1)throw fault('profile_unavailable','browser.profiles');
  if(selected[0].session_id!==input.sessionId)throw fault('session_changed','browser.profiles');
  return profiles;
}
/** 同一适配器兼容同步值与Node Promise，不改变浏览器参数/选区合同。
 * @param {any} value @param {(value:any)=>any} next */
function chain(value,next){return value&&typeof value.then==='function'?value.then(next):next(value);}
/** @param {NodeContext|SyncContext} ctx @param {ReturnType<typeof inputSnapshot>} input */
function browserPort(ctx,input){
  if(typeof ctx.browser?.profiles!=='function'||typeof ctx.browser?.call!=='function')throw fault('browser_unavailable','browser.profiles');
  /** @param {any} options */
  const profiles=options=>{check(ctx);return chain(ctx.browser.profiles(options),value=>{check(ctx);return profileSession(value,input);});};
  return {...ctx.browser,profiles,
    /** @param {string} method @param {any[]} [args] @param {any} [options] */
    call(method,args=[],options={}){
      const invoke=()=>{check(ctx);return ctx.browser.call(method,args,options);};
      return ['tabs.create','tabs.update','windows.update'].includes(method)
        ?chain(profiles({timeoutMs:input.timeoutMs}),invoke):invoke();
    }};
}
/** @param {unknown} snapshot */
function query(snapshot){
  const value=/** @type {{text?:unknown,truncated?:unknown}|null} */(snapshot);
  if(!value||typeof value.text!=='string'||typeof value.truncated!=='boolean'||value.text.length>128||value.text.includes('\0')||value.truncated&&value.text.length!==128)throw fault('invalid_response','selection.read_text');
  try{encodeURIComponent(value.text);}catch{throw fault('invalid_response','selection.read_text');}
  return {text:value.text,selectionState:/** @type {'text'|'empty'} */(value.text.length?'text':'empty'),queryUtf16Units:value.text.length,truncated:value.truncated};
}
/** @param {any} value @param {number} windowId @param {number|undefined} tabId */
function target(value,windowId,tabId){
  if(!value||!id(value.id)||!id(value.windowId))throw fault('invalid_response');
  if(value.windowId!==windowId||tabId!==undefined&&value.id!==tabId)throw fault('target_changed');
  return {tabId:value.id,windowId:value.windowId};
}
/** @param {any} error @param {string} method */
function partialError(error,method){
  return {code:typeof error?.code==='string'&&/^[a-z_]{1,64}$/.test(error.code)?error.code:'search_workflow_failed',method,
    effect_state:error?.effectState==='not_started'?'partial':'unknown'};
}
/** @param {NodeContext|SyncContext} ctx @returns {Generator<any,Result,any>} */
function* steps(ctx,recent=false){
  const requested=recent?recentInputSnapshot(ctx.input):inputSnapshot(ctx.input);check(ctx);
  // 错误直接抛出；只有成功空快照进入空查询，绝不按错误码推测空值。
  const selected=query(yield {kind:'selection'});check(ctx);
  const metadata={selectionState:selected.selectionState,queryUtf16Units:selected.queryUtf16Units,truncated:selected.truncated};
  const legacy=searchUrl(selected.text,'legacy-v2').url,iri=searchUrl(selected.text,'iri-v3').url;
  if(requested.uriMode===undefined&&legacy!==iri)throw fault('search_uri_mode_required','script.query');
  const url=requested.uriMode==='iri-v3'?iri:legacy;
  const input=/** @type {ReturnType<typeof inputSnapshot>} */(recent
    ?{...requested,...(yield {kind:'route',input:requested})}:requested);
  const browser=recent?fixedWindowBrowser(ctx.browser,input,()=>check(ctx)):browserPort(ctx,input);
  const route={profile:input.profile,windowId:input.windowId,timeoutMs:input.timeoutMs,activate:true,focusWindow:true};
  const existing=yield {kind:'default-tab',browser,input:route};
  if(existing.status!=='completed')return {status:existing.status,searchSubmitted:false,...metadata,workflow:existing};
  const workflow={...existing,steps:[...existing.steps]};
  const options={profile:input.profile,timeoutMs:input.timeoutMs};
  let method='tabs.get';
  let navigationAttempted=false;
  /** @type {boolean|'unknown'} */
  let searchSubmitted=false;
  try{
    check(ctx);
    if(!workflow.target||!id(workflow.target.tabId)||workflow.target.windowId!==input.windowId)throw fault('invalid_response');
    const known=target(yield {kind:'browser',browser,method,args:[workflow.target.tabId],options},input.windowId,workflow.target.tabId);
    method='tabs.update';check(ctx);navigationAttempted=true;
    const updated=yield {kind:'browser',browser,method,args:[known.tabId,{url,active:true}],options};
    searchSubmitted=true;
    // 调用已确认后先保留步骤，即使回执缺少身份也不能声称没有副作用。
    workflow.steps.push({method,...known});
    check(ctx);
    target(updated,input.windowId,known.tabId);
    if(updated.active!==true)throw fault('activation_unconfirmed',method);
    return {status:'submitted',searchSubmitted:true,...metadata,workflow};
  }catch(error){
    workflow.status='partial';workflow.error=partialError(error,method);
    if(!searchSubmitted&&navigationAttempted&&/** @type {any} */(error)?.effectState!=='not_started')searchSubmitted='unknown';
    return {status:'partial',searchSubmitted,...metadata,workflow};
  }
}
/** @param {NodeContext|SyncContext} ctx @param {any} request @param {boolean} asynchronous */
function invoke(ctx,request,asynchronous){
  check(ctx);
  if(request.kind==='route')return resolveRecentWindow(ctx.browser,{profile:request.input.profile,timeoutMs:request.input.timeoutMs},{check:()=>check(ctx)});
  if(request.kind==='selection'){
    if(typeof ctx.desktop?.readSelectionText!=='function')throw fault('selection_unavailable','selection.read_text');
    return ctx.desktop.readSelectionText({overflow:'truncate'});
  }
  if(request.kind==='default-tab'){
    const scoped={...ctx,input:request.input,browser:request.browser};
    return asynchronous?runWorkflow(/** @type {NodeContext} */(scoped),'create-default-tab'):runDefaultTabSync(/** @type {SyncContext} */(scoped));
  }
  return request.browser.call(request.method,request.args,request.options);
}
/** @param {NodeContext} ctx @returns {Promise<Result>} */
export async function runSelectionNode(ctx,recent=false){
  const flow=steps(ctx,recent);let step=flow.next();
  while(!step.done){let value;try{value=await invoke(ctx,step.value,true);}catch(error){step=flow.throw(error);continue;}step=flow.next(value);}
  return step.value;
}
/** @param {SyncContext} ctx @returns {Result} */
export function runSelectionScript(ctx,recent=false){
  const flow=steps(ctx,recent);let step=flow.next();
  while(!step.done){let value;try{value=invoke(ctx,step.value,false);}catch(error){step=flow.throw(error);continue;}step=flow.next(value);}
  return step.value;
}

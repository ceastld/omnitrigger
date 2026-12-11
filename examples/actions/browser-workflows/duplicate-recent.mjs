import {resolveRecentWindow,fixedWindowBrowser,routeInput} from './recent-window-route.mjs';
import {runDuplicateTab,runDuplicateTabSync} from './workflows.mjs';
/** @typedef {{profile:string,timeoutMs?:number,focusWindow?:boolean}} DuplicateRecentInput */
/** @param {any} ctx */
function prepare(ctx){
  const raw=ctx.input;
  if(!raw||typeof raw!=='object'||Array.isArray(raw)||Reflect.ownKeys(raw).some(k=>typeof k!=='string'||!['profile','timeoutMs','focusWindow'].includes(k))||raw.focusWindow!==undefined&&typeof raw.focusWindow!=='boolean')throw Object.assign(new Error('复制最近窗口标签的参数无效。'),{code:'invalid_input',method:'script.parameters',effectState:'not_started'});
  const input=Object.freeze({...routeInput({profile:raw.profile,timeoutMs:raw.timeoutMs}),focusWindow:raw.focusWindow===true});
  const check=()=>{if(ctx.signal?.aborted)throw Object.assign(new Error('动作已取消。'),{code:'cancelled',method:'browser.route',effectState:'not_started'});};
  check();return{input,check};
}
/** @param {any} ctx @param {ReturnType<typeof prepare>} prepared @param {import('./recent-window-route.mjs').WindowRoute} route */
function scoped(ctx,prepared,route){
  return{...ctx,browser:fixedWindowBrowser(ctx.browser,route,prepared.check),input:{profile:route.profile,windowId:route.windowId,tabId:route.tabId,timeoutMs:route.timeoutMs,focusWindow:prepared.input.focusWindow}};
}
/** @param {Pick<import('./sdk/api').ActionContext,'input'|'browser'|'signal'>} ctx */
export async function runDuplicateRecent(ctx){
  const prepared=prepare(ctx),route=await resolveRecentWindow(ctx.browser,{profile:prepared.input.profile,timeoutMs:prepared.input.timeoutMs},{activeTab:true,check:prepared.check});
  return runDuplicateTab(scoped(ctx,prepared,route));
}
/** @param {Pick<ScriptContext,'input'|'browser'>} ctx */
export function runDuplicateRecentSync(ctx){
  const prepared=prepare(ctx),route=resolveRecentWindow(ctx.browser,{profile:prepared.input.profile,timeoutMs:prepared.input.timeoutMs},{activeTab:true,check:prepared.check});
  if(route&&typeof /** @type {any} */(route).then==='function')throw Object.assign(new Error('同步入口不能使用异步浏览器端口。'),{code:'invalid_response',effectState:'not_started',method:'browser.route'});
  return runDuplicateTabSync(scoped(ctx,prepared,/** @type {import('./recent-window-route.mjs').WindowRoute} */(route)));
}

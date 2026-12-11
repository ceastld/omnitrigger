// 执行实际共享factory/Node-host函数/同步sdk.js与实际路由入口；宿主仅内存JSON回执。
import test from 'node:test';
import assert from 'node:assert/strict';
import {readFileSync} from 'node:fs';
import {resolve} from 'node:path';
import {main as duplicate} from '../examples/actions/browser-workflows/duplicate-recent-script.mjs';
const here=new URL('../',import.meta.url),source=readFileSync(new URL('crates/omnitrigger-actions/runtime/browser-api.js',here),'utf8');
const factory=Function(source+'\nreturn createBrowserApi;')();
for(const asynchronous of [false,true])test(`${asynchronous?'Node':'Script'}实际factory支持并快照expectedSessionId，profiles拒绝该字段`,async()=>{
 const calls=[];const browser=factory((...args)=>{calls.push(args);return asynchronous?Promise.resolve({done:true}):{done:true};});
 const options={profile:'work',expectedSessionId:'old',timeoutMs:1000},pending=browser.call('tabs.duplicate',[7],options);options.expectedSessionId='new';await pending;
 assert.deepEqual(calls[0].slice(0,3),['tabs.duplicate',[7],{profile:'work',expectedSessionId:'old',timeoutMs:1000}]);
 for(const expectedSessionId of ['',null,0,{},'x'.repeat(129),'\ud800'])assert.throws(()=>browser.call('tabs.duplicate',[7],{expectedSessionId}),e=>['invalid_input','invalid_request'].includes(e.code)&&e.effectState==='not_started');
 assert.throws(()=>browser.profiles({expectedSessionId:'old'}),e=>e.code==='invalid_input');assert.equal(calls.length,1);
 await browser.call('tabs.get',[7],{profile:'work'});assert.deepEqual(calls[1][2],{profile:'work'});
});
function actualNodeHost(client,bridge={}){
 const host=readFileSync(new URL('crates/omnitrigger-actions/runtime/host.mjs',here),'utf8');
 const options=host.slice(host.indexOf('function browserOptions('),host.indexOf('async function connectedBrowser('));
 const request=host.slice(host.indexOf('function browserRequest('),host.indexOf('const browser = createBrowserApi'));
 const pending=new Set();const run=Function('dependencies',`const {fault,browserDeadline,controller,browserPending,connectedBrowser,checkCancelled,request,nativeCall}=dependencies;${options}\n${request}\nreturn browserRequest;`)({fault:(code,message)=>Object.assign(Error(message),{code}),browserDeadline:Date.now()+60000,controller:new AbortController(),browserPending:pending,connectedBrowser:async()=>client,checkCancelled:()=>{},...bridge});
 return{browser:factory(run,fn=>async(...args)=>fn(...args)),pending};
}
for(const capability of [undefined,false,'true'])test(`实际Node-host对旧SDK/broker能力${capability}在call前拒绝`,async()=>{
 const calls=[],client={supportsSessionBinding:capability,call:async(...a)=>{calls.push(a);return true;}};const f=actualNodeHost(client);
 await assert.rejects(f.browser.call('tabs.duplicate',[7],{profile:'work',expectedSessionId:'old'}),e=>e.code==='session_binding_unsupported'&&e.effectState==='not_started');assert.equal(calls.length,0);assert.equal(f.pending.size,0);
 assert.equal(await f.browser.call('tabs.get',[7],{profile:'work'}),true);assert.equal(calls.length,1);
});
test('实际Node-host把绑定选项传到新SDK，不增加调用/不吞unknown',async()=>{
 const calls=[],client={supportsSessionBinding:true,call:async(...args)=>{calls.push(args);throw Object.assign(Error('synthetic'),{code:'result_unknown',effectState:'unknown'});}},f=actualNodeHost(client);
 await assert.rejects(f.browser.call('tabs.duplicate',[7],{profile:'work',expectedSessionId:'old'}),e=>e.code==='result_unknown'&&e.effectState==='unknown');assert.equal(calls.length,1);assert.equal(calls[0][2].expectedSessionId,'old');
});
test('应用桥在 SDK 只支持普通调用时转发绑定会话',async()=>{
 const calls=[],f=actualNodeHost({call(){assert.fail('不允许退回无会话调用');}},{
  request:{native:true,browser_native_binding:true},
  nativeCall:async(method,params)=>{calls.push({method,params});return {has_value:true,value:null};},
 });
 assert.equal(await f.browser.call('tabs.get',[7],{profile:'work',expectedSessionId:'old'}),null);
 assert.deepEqual(calls,[{method:'browser.call',params:{method:'tabs.get',args:[7],options:{profile:'work',expectedSessionId:'old',timeoutMs:10000}}}]);
});
const root=resolve('.'),runtime=resolve(root,'crates/omnitrigger-actions/runtime');
const shared=['desktop-api.js','clipboard-history-api.js','process-capture-api.js','actions-api.js','state-api.js'].map(name=>readFileSync(resolve(runtime,name),'utf8')).join('\n')+'\n'+source+'\n'+readFileSync(resolve(root,'tools/js-engine-probe/src/sdk.js'),'utf8');
function synchronous(spec={}){
 const own=[{browser_instance_id:'own',session_id:'old'}],window={id:4,type:'normal'},tab={id:7,windowId:4,active:true};
 const replies=[['profiles',own],['windows.getLastFocused',window],['windows.get',{...window,tabs:[tab]}],['profiles',own],['profiles',own],['tabs.get',tab],['profiles',own],['windows.get',window],['profiles',own],['tabs.duplicate',{id:9,windowId:4,active:true}],['profiles',own],['windows.get',window],['profiles',own],['windows.update',{id:4,focused:true}]];
 const requests=[];let at=0;const ctx=Function('ctx','globalThis',shared+'\nreturn ctx;')({input:{profile:'own',focusWindow:true},invocation:{},__nativeContext:{connection:{port:1,token:'synthetic'}}},{__hostCall:serialized=>{
  const request=JSON.parse(serialized);requests.push(request);if(request.kind==='delay')return JSON.stringify({ok:true,value:null});assert.equal(request.kind,'native');
  const method=request.method==='browser.profiles'?'profiles':request.params.method,[expected,value]=replies[at++];assert.equal(method,expected);
  if(method!=='profiles')assert.deepEqual(request.params.options,{profile:'own',timeoutMs:10000,expectedSessionId:'old'});
  if(spec.unsupported&&method==='windows.getLastFocused')return JSON.stringify({ok:false,error:{code:'session_binding_unsupported',message:'old broker',effect_state:'not_started'}});
  return JSON.stringify({ok:true,value:method==='profiles'?value:{has_value:true,value}});
 }});
 for(let i=0;i<(spec.delay??0);i++)ctx.delay(0);
 return{ctx,requests};
}
test('实际同步sdk.js与实际新路由：所有call含固定期望session，14次仍在32预算内',()=>{
 const f=synchronous({delay:18}),result=duplicate(f.ctx);assert.equal(result.status,'completed');assert.deepEqual(result.target,{tabId:9,windowId:4});assert.equal(f.requests.length,32);assert.throws(()=>f.ctx.delay(0),/32/);
});
test('实际同步路由遇到旧broker能力拒绝时无任何复制或聚焦派发',()=>{
 const f=synchronous({unsupported:true});assert.throws(()=>duplicate(f.ctx),e=>e.code==='session_binding_unsupported'&&e.effectState==='not_started');assert.equal(f.requests.some(q=>['tabs.duplicate','windows.update'].includes(q.params?.method)),false);assert.equal(f.requests.length,2);
});
test('两个包的强绑定路由模块逐字相同',()=>assert.equal(readFileSync(new URL('examples/actions/common-search/recent-window-route.mjs',here),'utf8'),readFileSync(new URL('examples/actions/browser-workflows/recent-window-route.mjs',here),'utf8')));

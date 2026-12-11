// 执行真正的两个ESM入口和既有SDK/workflow模块；宿主仅记录JSON，无UIA、Clipboard或浏览器。
import assert from 'node:assert/strict';
import {readFileSync} from 'node:fs';
import test from 'node:test';
import nodeEntry from './selection-node.mjs';
import {main as scriptEntry} from './selection-script.mjs';
const root=new URL('../../../',import.meta.url),runtime=new URL('crates/omnitrigger-actions/runtime/',root);
const factory=Function(readFileSync(new URL('desktop-api.js',runtime),'utf8')+'\nreturn createDesktopApi;')();
const shared=['desktop-api.js','browser-api.js','clipboard-history-api.js','process-capture-api.js','actions-api.js','state-api.js'].map(n=>readFileSync(new URL(n,runtime),'utf8')).join('\n')+'\n'+readFileSync(new URL('tools/js-engine-probe/src/sdk.js',root),'utf8');
const route={profile:'own',sessionId:'session',windowId:4,uriMode:'iri-v3'};
const plain=value=>JSON.parse(JSON.stringify(value));
function fixture(spec={},asynchronous=false,sharedSdk=false){
  const calls=[],input={...route,...spec.input};const signal={aborted:false};let creates=0;
  const fail=method=>{if(spec.failAt===method)throw Object.assign(Error('PRIVATE'),{code:spec.code??'timeout',effectState:spec.effect??'not_started'});};
  const profiles=()=>{calls.push({method:'profiles'});fail('profiles');return spec.profiles??[{browser_instance_id:'own',session_id:spec.sessionChanged&&creates?'changed':'session'}];};
  const browserCall=(method,args,options)=>{
    calls.push({method,args:plain(args),options:plain(options)});fail(method);
    if(method==='windows.get')return{id:spec.wrongWindow?99:4,type:'normal'};
    if(method==='tabs.create'){creates++;if(spec.mutateInput)Object.assign(input,{profile:'other',sessionId:'other',windowId:99,uriMode:'legacy-v2'});return{id:7,windowId:4,active:true};}
    if(method==='windows.update')return{id:4,focused:spec.unconfirmedFocus?false:true};
    if(method==='tabs.get')return{id:7,windowId:spec.movedTab?99:4,active:true};
    if(method==='tabs.update'){if(spec.cancelDuringNavigation)signal.aborted=true;return spec.badNavigation?undefined:{id:7,windowId:4,active:true};}
    throw Error('禁止多余调用 '+method);
  };
  const selection=(method,params)=>{calls.push({method,params:plain(params)});assert.equal(method,'selection.read_text');assert.deepEqual(params,{overflow:'truncate'});fail(method);if(spec.cancelAfterRead)signal.aborted=true;return spec.snapshot??{text:'plain',truncated:false};};
  if(sharedSdk){
    const requests=[];const ctx=Function('ctx','globalThis',shared+'\nreturn ctx;')({input,invocation:{},__nativeContext:{connection:{port:1,token:'synthetic'}}},{__hostCall:serialized=>{
      const request=JSON.parse(serialized);requests.push(request);try{
        let value=null;
        if(request.kind==='native'){
          if(request.method==='selection.read_text')value=selection(request.method,request.params);
          else if(request.method==='browser.profiles')value=profiles();
          else if(request.method==='browser.call')value={has_value:true,value:browserCall(request.params.method,request.params.args,request.params.options)};
          else throw Error('禁止多余wire '+request.method);
        }else assert.equal(request.kind,'delay');
        return JSON.stringify({ok:true,value});
      }catch(error){return JSON.stringify({ok:false,error:{code:error.code??'unexpected',message:'PRIVATE',effect_state:error.effectState??'not_started'}});}
    }});
    return{ctx,calls,input,requests};
  }
  const desktop=factory((method,params)=>asynchronous?Promise.resolve().then(()=>selection(method,params)):selection(method,params)).desktop;
  const browser=asynchronous?{profiles:async()=>profiles(),call:async(...args)=>browserCall(...args)}:{profiles,call:browserCall};
  const ctx={input,signal,desktop,browser};
  for(const key of ['clipboard','open','process','fs'])Object.defineProperty(ctx,key,{get(){throw Error('禁止访问 '+key);}});
  return{ctx,calls,input};
}
for(const asynchronous of [false,true]){
  const entry=asynchronous?nodeEntry:scriptEntry;
  test(`${asynchronous?'Node':'同步'}真正入口提交新标签查询，显式truncate且无Clipboard`,async()=>{
    const f=fixture({},asynchronous);const result=await entry(f.ctx);
    assert.equal(result.status,'submitted');assert.equal(result.searchSubmitted,true);assert.equal(result.selectionState,'text');
    assert.equal(f.calls[0].method,'selection.read_text');
    const nav=f.calls.find(c=>c.method==='tabs.update');assert.deepEqual(nav.args,[7,{url:'https://www.google.com.hk/search?q=plain',active:true}]);
    assert.equal(f.calls.filter(c=>c.method==='tabs.create').length,1);assert.equal(result.workflow.addressBarRequested,false);
    assert.equal(JSON.stringify(result).includes('https://'),false);
    assert.equal(JSON.stringify(result).includes('plain'),false);
  });
  test(`${asynchronous?'Node':'同步'}成功空选区明确提交空查询，保留截取元数据`,async()=>{
    for(const snapshot of [{text:'',truncated:false},{text:'A'.repeat(128),truncated:true}]){
      const f=fixture({snapshot},asynchronous),result=await entry(f.ctx);
      assert.equal(result.selectionState,snapshot.text?'text':'empty');assert.equal(result.truncated,snapshot.truncated);
      assert.equal(result.queryUtf16Units,snapshot.text.length);assert.equal(result.searchSubmitted,true);
      if(!snapshot.text)assert.equal(f.calls.find(c=>c.method==='tabs.update').args[1].url,'https://www.google.com.hk/search?q=');
    }
  });
  test(`${asynchronous?'Node':'同步'}provider/失焦/timeout及旧空错误均停止，不伪装空`,async()=>{
    for(const code of ['selection_unavailable','target_changed','timeout','selection_empty']){
      const f=fixture({failAt:'selection.read_text',code},asynchronous);
      await assert.rejects(async()=>entry(f.ctx),e=>e.code===code);assert.deepEqual(f.calls.map(c=>c.method),['selection.read_text']);
    }
  });
  test(`${asynchronous?'Node':'同步'}输入快照、session与窗口核验阻止换目标`,async()=>{
    const changed=fixture({mutateInput:true},asynchronous);assert.equal((await entry(changed.ctx)).status,'submitted');
    assert(changed.calls.filter(c=>c.options).every(c=>c.options.profile==='own'));
    const wrong=fixture({wrongWindow:true},asynchronous);await assert.rejects(async()=>entry(wrong.ctx),e=>e.code==='target_changed');assert.equal(wrong.calls.some(c=>c.method==='tabs.create'),false);
    const reconnect=fixture({sessionChanged:true},asynchronous);const result=await entry(reconnect.ctx);assert.equal(result.status,'partial');assert.equal(result.workflow.error.code,'session_changed');assert.equal(reconnect.calls.some(c=>c.method==='tabs.update'),false);
  });
  test(`${asynchronous?'Node':'同步'}修改后的失败保留partial和已知目标，未知导航不重派`,async()=>{
    for(const spec of [{unconfirmedFocus:true},{movedTab:true},{badNavigation:true},{cancelDuringNavigation:true},{failAt:'tabs.update',effect:'unknown'}]){
      const f=fixture(spec,asynchronous);const result=await entry(f.ctx);
      assert.equal(result.status,'partial');assert.equal(result.searchSubmitted,spec.badNavigation||spec.cancelDuringNavigation?true:spec.failAt?'unknown':false);assert.deepEqual(plain(result.workflow.target),{tabId:7,windowId:4});
      assert.equal(f.calls.filter(c=>c.method==='tabs.create').length,1);assert(f.calls.filter(c=>c.method==='tabs.update').length<=1);
    }
  });
}
test('未知URI模式差异明确拒绝；显式模式逐字复用冻结URI链',async()=>{
  const unknown=fixture({snapshot:{text:'a&b',truncated:false},input:{uriMode:undefined}});
  assert.throws(()=>scriptEntry(unknown.ctx),e=>e.code==='search_uri_mode_required');assert.equal(unknown.calls.length,1);
  const explicit=fixture({snapshot:{text:'a&b',truncated:false}});scriptEntry(explicit.ctx);
  assert.equal(explicit.calls.find(c=>c.method==='tabs.update').args[1].url,'https://www.google.com.hk/search?q=a%2526b');
});
test('参数与坏快照不进入浏览器，取消不执行后续步骤',()=>{
  for(const input of [{profile:undefined},{sessionId:''},{windowId:'1'},{text:'bypass'},{osTarget:{}},{tabId:7}]){
    const f=fixture({input});assert.throws(()=>scriptEntry(f.ctx),e=>e.code==='invalid_input');assert.equal(f.calls.length,0);
  }
  const f=fixture({snapshot:{text:'',truncated:true}});assert.throws(()=>scriptEntry(f.ctx),e=>e.code==='invalid_response');assert.equal(f.calls.length,1);
  const cancelled=fixture({cancelAfterRead:true});assert.throws(()=>scriptEntry(cancelled.ctx),e=>e.code==='cancelled');assert.equal(cancelled.calls.length,1);
  const missing=fixture();missing.ctx.desktop={};assert.throws(()=>scriptEntry(missing.ctx),e=>e.code==='selection_unavailable');assert.equal(missing.calls.length,0);
  const missingBrowser=fixture();missingBrowser.ctx.browser={};assert.throws(()=>scriptEntry(missingBrowser.ctx),e=>e.code==='browser_unavailable');assert.equal(missingBrowser.calls.length,1);
});
test('同步真正入口在实际共享SDK32预算内执行；不依赖URL全局或地址栏注入',()=>{
  const saved=globalThis.URL;try{
    globalThis.URL=undefined;const f=fixture({},false,true);for(let i=0;i<22;i++)f.ctx.delay(0);
    const value=scriptEntry(f.ctx);assert.equal(typeof value?.then,'undefined');assert.equal(value.status,'submitted');assert.equal(f.requests.length,32);
    assert.throws(()=>f.ctx.desktop.readSelectionText());assert.equal(f.requests.length,32);
  }finally{globalThis.URL=saved;}
});
test('新增清单与调用引用保持正确入口，旧动作记录不改',()=>{
  const manifest=JSON.parse(readFileSync(new URL('action.json',import.meta.url),'utf8'));
  for(const [file,id,runtime,entry] of [['selection-call.json','search-current-selection','node','selection-node.mjs'],['selection-script-call.json','search-current-selection-script','script','selection-script.mjs']]){
    const call=JSON.parse(readFileSync(new URL(file,import.meta.url),'utf8'));const definition=manifest.actions.find(a=>a.id===id);
    assert.equal(call.package_id,manifest.id);assert.equal(call.action_id,id);assert.equal(call.action_version,definition.version);assert.equal(definition.runtime,runtime);assert.equal(definition.entry,entry);assert(definition.single_instance);
  }
  assert.equal(manifest.actions.find(a=>a.id==='web-search').entry,'search.js');assert.equal(manifest.actions.find(a=>a.id==='open-or-search').entry,'open-or-search.js');
});
test('随包浏览器工作流仅改类型锚点，运行体与已有模块一致',()=>{
  const canonical=readFileSync(new URL('../browser-workflows/workflows.mjs',import.meta.url),'utf8').replaceAll("import('./sdk/api')","import('./sdk/node-api')");
  const bundled=readFileSync(new URL('browser-workflows.mjs',import.meta.url),'utf8');
  assert.equal(bundled.replaceAll('\r\n','\n'),canonical.replaceAll('\r\n','\n'));
});

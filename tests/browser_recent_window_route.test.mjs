import test from 'node:test';
import assert from 'node:assert/strict';
import {readFileSync,lstatSync} from 'node:fs';
import {resolve} from 'node:path';
import searchNode from '../examples/actions/common-search/selection-recent-node.mjs';
import {main as searchScript} from '../examples/actions/common-search/selection-recent-script.mjs';
import duplicateNode from '../examples/actions/browser-workflows/duplicate-recent-node.mjs';
import {main as duplicateScript} from '../examples/actions/browser-workflows/duplicate-recent-script.mjs';
import explicitSearchNode from '../examples/actions/common-search/selection-node.mjs';
import {main as explicitSearchScript} from '../examples/actions/common-search/selection-script.mjs';
import explicitDuplicateNode from '../examples/actions/browser-workflows/duplicate-tab.mjs';
import {main as explicitDuplicateScript} from '../examples/actions/browser-workflows/duplicate-tab-script.mjs';
import {resolveRecentWindow,fixedWindowBrowser} from '../examples/actions/common-search/recent-window-route.mjs';
const read=path=>{assert.equal(lstatSync(path).mode&0o170000,0o100000);return readFileSync(path,'utf8');};
const root=resolve('.'),runtime=resolve(root,'crates/omnitrigger-actions/runtime');
const factory=Function(read(resolve(runtime,'browser-api.js'))+'\nreturn createBrowserApi;')();
const desktopFactory=Function(read(resolve(runtime,'desktop-api.js'))+'\nreturn createDesktopApi;')();
const sdk=['desktop-api.js','browser-api.js','clipboard-history-api.js','process-capture-api.js','actions-api.js','state-api.js'].map(n=>read(resolve(runtime,n))).join('\n')+'\n'+read(resolve(root,'tools/js-engine-probe/src/sdk.js'));
const plain=value=>JSON.parse(JSON.stringify(value));
const mutations=new Set(['tabs.create','tabs.duplicate','tabs.update','windows.update']);
function fixture(spec={},asynchronous=false,shared=false){
  const calls=[],requests=[],input={profile:'own',...(spec.input??{})},signal={aborted:false};
  let count=0,profileCalls=0,getCalls=0;
  const wire=(method,args,options,isProfiles)=>{
    if(isProfiles){
      calls.push({method:'profiles',options:plain(options)});profileCalls++;
      if(spec.failProfileAt===profileCalls)throw Object.assign(Error('synthetic'),{code:'timeout',effectState:'unknown',method:'browser.profiles'});
      const session=spec.reconnectAfterMutation&&count>0||spec.changeSessionAt===profileCalls?'changed':'session';
      const result=spec.profiles??[{browser_instance_id:'other',session_id:'other-session'},{browser_instance_id:'own',session_id:session}];
      if(spec.mutateInput&&profileCalls===1)Object.assign(input,{profile:'other',windowId:99,sessionId:'other',focusWindow:true});
      return result;
    }
    calls.push({method,args:plain(args),options:plain(options)});
    assert.deepEqual(options,{profile:'own',timeoutMs:10000,...(spec.explicit?{}:{expectedSessionId:'session'})});
    if(spec.failAt===method)throw Object.assign(Error('synthetic'),{code:'timeout',effectState:spec.effect??'unknown',method});
    if(method==='windows.getLastFocused')return{id:4,type:spec.popup?'popup':'normal',focused:false};
    if(method==='windows.get'){
      getCalls++;
      if(spec.abortAfterGet===getCalls)signal.aborted=true;
      return{id:spec.wrongWindowAt===getCalls?99:4,type:spec.windowClosedAfterMutation&&count>0?'popup':'normal',tabs:spec.tabs??[{id:7,windowId:4,active:true},{id:8,windowId:4,active:false}]};
    }
    if(method==='tabs.get')return{id:7,windowId:spec.movedSource?99:4,active:false};
    if(mutations.has(method)){
      count++;
      if(method==='tabs.create')return{id:7,windowId:4,active:true};
      if(method==='tabs.duplicate')return{id:spec.sameCopyId?7:9,windowId:4,active:true};
      if(method==='windows.update')return{id:4,focused:spec.badFocus?false:true};
      if(method==='tabs.update')return{id:7,windowId:4,active:true};
    }
    throw Error('未授权额外方法 '+method);
  };
  const selection=(method,params)=>{
    calls.push({method,params:plain(params)});assert.equal(method,'selection.read_text');assert.deepEqual(params,{overflow:'truncate'});
    if(spec.selectionError)throw Object.assign(Error('synthetic'),{code:spec.selectionError,effectState:'not_started'});
    return spec.selection??{text:'plain',truncated:false};
  };
  let ctx;
  if(shared){
    ctx=Function('ctx','globalThis',sdk+'\nreturn ctx;')({input,invocation:{},__nativeContext:{connection:{port:1,token:'synthetic'}}},{__hostCall:serialized=>{
      const request=JSON.parse(serialized);requests.push(request);
      try{
        assert.equal(request.kind,'native');let value;
        if(request.method==='selection.read_text')value=selection(request.method,request.params);
        else if(request.method==='browser.profiles')value=wire(undefined,undefined,request.params.options,true);
        else if(request.method==='browser.call')value={has_value:true,value:wire(request.params.method,request.params.args,request.params.options,false)};
        else throw Error('未授权额外宿主调用 '+request.method);
        return JSON.stringify({ok:true,value});
      }catch(e){return JSON.stringify({ok:false,error:{code:e.code??'unexpected',message:'synthetic',method:e.method,effect_state:e.effectState??'not_started'}});}
    }});
  }else{
    const browser=factory((...args)=>asynchronous?Promise.resolve().then(()=>wire(...args)):wire(...args));
    const desktop=desktopFactory((...args)=>asynchronous?Promise.resolve().then(()=>selection(...args)):selection(...args)).desktop;
    ctx={input,browser,desktop,signal};
  }
  if(!shared)for(const key of ['clipboard','open','process','fs','ui'])Object.defineProperty(ctx,key,{get(){throw Error('禁止访问 '+key);}});
  return{ctx,calls,requests,input};
}
for(const async of [false,true]){
  const label=async?'Node':'Script',search=async?searchNode:searchScript,duplicate=async?duplicateNode:duplicateScript;
  for(const [operation,entry] of [['search',search],['duplicate',duplicate]]){
    test(`${label} ${operation} 明确profile后固定最近普通窗口且每次修改前复验`,async()=>{
      const f=fixture({},async),r=await entry(f.ctx);
      assert.equal(r.status,operation==='search'?'submitted':'completed');
      assert.equal(f.calls.filter(c=>c.method==='windows.getLastFocused').length,1);
      assert.deepEqual(f.calls.find(c=>c.method==='windows.getLastFocused').args,[{windowTypes:['normal']}]);
      const native=f.calls.filter(c=>c.method!=='selection.read_text');
      for(let i=0;i<native.length;i++)if(mutations.has(native[i].method)){
        assert.deepEqual(native.slice(i-3,i).map(c=>c.method),['profiles','windows.get','profiles']);
        assert.deepEqual(native[i-2].args,[4]);
      }
      assert(f.calls.filter(c=>c.options?.profile).every(c=>c.options.profile==='own'));
      assert.equal(f.calls.some(c=>c.method==='tabs.query'),false);
      if(operation==='search'){
        assert.equal(f.calls[0].method,'selection.read_text');assert.equal(r.workflow.addressBarRequested,false);
        assert.deepEqual(f.calls.find(c=>c.method==='tabs.update').args,[7,{url:'https://www.google.com.hk/search?q=plain',active:true}]);
      }else{
        assert.deepEqual(f.calls.find(c=>c.method==='tabs.duplicate').args,[7]);assert.deepEqual(r.target,{tabId:9,windowId:4});
        assert.equal(f.calls.some(c=>c.method==='windows.update'),false);
      }
    });
    test(`${label} ${operation} 缺省/歧义profile拒绝，不猜另一连接`,async()=>{
      for(const input of [{profile:undefined},{profile:''},{profile:'own',windowId:99},{profile:'own',sessionId:'old'}]){
        const f=fixture({input},async);await assert.rejects(async()=>entry(f.ctx),e=>e.code==='invalid_input');assert.equal(f.calls.length,0);
      }
      for(const profiles of [[{browser_instance_id:'other',session_id:'s'}],[{browser_instance_id:'own',session_id:'a'},{browser_instance_id:'own',session_id:'b'}]]){
        const f=fixture({profiles},async);await assert.rejects(async()=>entry(f.ctx),e=>['profile_unavailable','ambiguous_profile'].includes(e.code));
        assert.equal(f.calls.some(c=>mutations.has(c.method)),false);assert.equal(f.calls.some(c=>c.method==='windows.getLastFocused'),false);
      }
    });
    test(`${label} ${operation} 解析时重连/非普通窗口/固定ID不匹配拒绝`,async()=>{
      for(const spec of [{changeSessionAt:2},{popup:true},{wrongWindowAt:1}]){
        const f=fixture(spec,async);await assert.rejects(async()=>entry(f.ctx),e=>['session_changed','target_changed'].includes(e.code));
        assert.equal(f.calls.some(c=>mutations.has(c.method)),false);
      }
    });
    test(`${label} ${operation} 写前复验失败不会派发，unknown只读失败不变成未知写入`,async()=>{
      // profiles #1/#2 为解析，#3 原工作流选profile，#4 首次修改前。
      for(const spec of [{changeSessionAt:4},{failProfileAt:4}]){
        const f=fixture(spec,async),r=await entry(f.ctx);assert.equal(r.status,'failed');
        assert.equal(f.calls.some(c=>mutations.has(c.method)),false);
        const receipt=operation==='search'?r.workflow:r;assert.deepEqual(receipt.steps,[]);
        assert.equal(receipt.error.effect_state,'not_started');
      }
    });
    test(`${label} ${operation} 已创建后复验失败保留目标和partial，不重派`,async()=>{
      for(const spec of [{reconnectAfterMutation:true},{windowClosedAfterMutation:true}]){
        const f=fixture({...spec,input:operation==='duplicate'?{focusWindow:true}:{}},async),r=await entry(f.ctx),receipt=operation==='search'?r.workflow:r;
        assert.equal(r.status,'partial');assert.deepEqual(receipt.target,{tabId:operation==='search'?7:9,windowId:4});
        assert.equal(receipt.steps.length,1);assert.equal(f.calls.filter(c=>mutations.has(c.method)).length,1);
        if(operation==='search')assert.equal(r.searchSubmitted,false);
      }
    });
    test(`${label} ${operation} 参数发生外部修改也不换profile或窗口`,async()=>{
      const f=fixture({mutateInput:true},async),r=await entry(f.ctx);assert.equal(r.status,operation==='search'?'submitted':'completed');
      assert(f.calls.filter(c=>c.options?.profile).every(c=>c.options.profile==='own'));
      assert.equal(f.calls.filter(c=>c.method==='windows.getLastFocused').length,1);
    });
  }
  test(`${label} duplicate 固定窗口活动标签身份，缺失/重复/移动拒绝`,async()=>{
    for(const tabs of [[],[{id:7,windowId:4,active:true},{id:8,windowId:4,active:true}],[{id:7,windowId:99,active:true}],[{id:7,windowId:4,active:true},{id:7,windowId:4,active:false}]]){
      const f=fixture({tabs},async);await assert.rejects(async()=>duplicate(f.ctx),e=>['ambiguous_tab','invalid_response'].includes(e.code));assert.equal(f.calls.some(c=>mutations.has(c.method)),false);
    }
    const moved=fixture({movedSource:true},async);await assert.rejects(async()=>duplicate(moved.ctx),e=>e.code==='target_changed');assert.equal(moved.calls.some(c=>c.method==='tabs.duplicate'),false);
  });
  test(`${label} search 仍只把成功空快照作为空查询，错误直接停止`,async()=>{
    const empty=fixture({selection:{text:'',truncated:false}},async),r=await search(empty.ctx);assert.equal(r.searchSubmitted,true);assert.equal(r.selectionState,'empty');
    assert.equal(empty.calls.find(c=>c.method==='tabs.update').args[1].url,'https://www.google.com.hk/search?q=');
    for(const selectionError of ['selection_empty','selection_unavailable','target_changed','timeout']){
      const f=fixture({selectionError},async);await assert.rejects(async()=>search(f.ctx),e=>e.code===selectionError);assert.deepEqual(f.calls.map(c=>c.method),['selection.read_text']);
    }
  });
  test(`${label} search URI歧义在浏览器调用之前拒绝`,async()=>{
    const f=fixture({selection:{text:'a&b',truncated:false}},async);await assert.rejects(async()=>search(f.ctx),e=>e.code==='search_uri_mode_required');assert.deepEqual(f.calls.map(c=>c.method),['selection.read_text']);
  });
  test(`${label} 原显式ID开发入口继续使用既有路径`,async()=>{
    const sf=fixture({explicit:true,input:{sessionId:'session',windowId:4}},async),df=fixture({explicit:true,input:{windowId:4,tabId:7}},async);
    assert.equal((await(async?explicitSearchNode:explicitSearchScript)(sf.ctx)).status,'submitted');
    assert.equal((await(async?explicitDuplicateNode:explicitDuplicateScript)(df.ctx)).status,'completed');
    assert.equal([...sf.calls,...df.calls].some(c=>c.method==='windows.getLastFocused'),false);
  });
}
test('两个动作包携带逐字相同的路由模块',()=>{
  assert.equal(read(new URL('../examples/actions/common-search/recent-window-route.mjs',import.meta.url)),read(new URL('../examples/actions/browser-workflows/recent-window-route.mjs',import.meta.url)));
});
for(const [name,entry,input] of [['search',searchScript,{}],['duplicate',duplicateScript,{focusWindow:true}]])test(`实际共享同步SDK执行${name}真正入口，在32宿主预算内`,()=>{
  const old=globalThis.URL;globalThis.URL=undefined;
  try{
    const f=fixture({input},false,true),r=entry(f.ctx);assert.equal(typeof r?.then,'undefined');assert.equal(r.status,name==='search'?'submitted':'completed');
    assert(f.requests.length<=32);assert.equal(f.requests.length,name==='search'?20:14);
    assert.equal(f.requests.some(x=>x.kind!=='native'),false);
  }finally{globalThis.URL=old;}
});
test('取消发生在固定窗口复验中时没有修改',async()=>{
  const f=fixture({abortAfterGet:3},true),r=await searchNode(f.ctx);assert.equal(r.status,'failed');assert.equal(f.calls.some(c=>mutations.has(c.method)),false);
});
test('guard调用拒绝其他profile/window，不重新读取最近窗口',async()=>{
  const f=fixture(),route=await resolveRecentWindow(f.ctx.browser,{profile:'own'}),guard=fixedWindowBrowser(f.ctx.browser,route);
  for(const [method,args,options] of [['tabs.create',[{windowId:99}],{profile:'own'}],['windows.update',[99,{focused:true}],{profile:'own'}],['tabs.duplicate',[7],{profile:'other'}]])assert.throws(()=>guard.call(method,args,options),e=>e.code==='target_changed');
  assert.throws(()=>guard.call('tabs.remove',[7],{profile:'own'}),e=>e.code==='unsupported_api');
  assert.throws(()=>guard.profiles({profile:'other'}),e=>e.code==='invalid_input');
  assert.equal(f.calls.some(c=>mutations.has(c.method)),false);assert.equal(f.calls.filter(c=>c.method==='windows.getLastFocused').length,1);
});

for(const async of [false,true])for(const [operation,entry] of [['search',async?searchNode:searchScript],['duplicate',async?duplicateNode:duplicateScript]]){
  test(`${async?'Node':'Script'} ${operation} 修改结果unknown不重试且不被只读guard改写`,async()=>{
    const method=operation==='search'?'tabs.create':'tabs.duplicate',f=fixture({failAt:method,effect:'unknown'},async),r=await entry(f.ctx),receipt=operation==='search'?r.workflow:r;
    assert.equal(r.status,'unknown');assert.equal(receipt.error.effect_state,'unknown');assert.equal(f.calls.filter(c=>c.method===method).length,1);assert.equal(receipt.steps.length,0);
  });
  test(`${async?'Node':'Script'} ${operation} 最后一次session/窗口复验变化仍不写入`,async()=>{
    // #5 是第一笔修改前的最后 profiles；搜索原流程多读一次窗口，复制原流程只读标签。
    for(const spec of [{changeSessionAt:5},{wrongWindowAt:operation==='search'?3:2}]){
      const f=fixture(spec,async),r=await entry(f.ctx);assert.equal(r.status,'failed');assert.equal(f.calls.some(c=>mutations.has(c.method)),false);
    }
  });
}
for(const [name,entry,input] of [['search',searchScript,{}],['duplicate',duplicateScript,{focusWindow:true}]])test(`实际共享SDK ${name} 复验错误保留not_started/partial`,()=>{
  for(const spec of [{failProfileAt:4},{reconnectAfterMutation:true}]){
    const f=fixture({...spec,input},false,true),r=entry(f.ctx),receipt=name==='search'?r.workflow:r;
    assert.equal(r.status,spec.failProfileAt?'failed':'partial');assert.equal(receipt.error.effect_state,spec.failProfileAt?'not_started':'partial');
    assert.equal(f.calls.filter(c=>mutations.has(c.method)).length,spec.failProfileAt?0:1);assert(f.requests.length<=32);
  }
});
test('四个新清单记录和调用模板使用现有引用格式，模板无临时窗口/session',()=>{
  for(const [name,ids] of [['common-search',['search-selection-recent-window','search-selection-recent-window-script']],['browser-workflows',['duplicate-recent-window-tab','duplicate-recent-window-tab-script']]]){
    const base=new URL(`../examples/actions/${name}/`,import.meta.url),manifest=JSON.parse(read(new URL('action.json',base)));
    for(const [i,id] of ids.entries()){
      const action=manifest.actions.find(a=>a.id===id);assert(action);assert.equal(action.runtime,i?'script':'node');assert.equal(action.single_instance,true);
      const call=JSON.parse(read(new URL(action.entry.replace('.mjs','-call.json'),base)));
      assert.deepEqual(call,{package_id:manifest.id,action_id:id,action_version:1,input:{}});
    }
  }
});

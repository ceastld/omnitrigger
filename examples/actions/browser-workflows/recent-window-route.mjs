// 两个动作包携带本文件的逐字相同副本；运行时导入始终留在包内。
/** @typedef {{profile:string,sessionId:string,windowId:number,timeoutMs:number,tabId?:number}} WindowRoute */
/** @param {string} code @param {string} method */
function fault(code,method){return Object.assign(new Error('明确浏览器的固定窗口路由未获确认。'),{code,method,effectState:'not_started'});}
/** @param {unknown} value */
function identity(value){
  if(typeof value!=='string'||!value.length||value.length>128||value.trim()!==value||/[\u0000-\u001f\u007f]/.test(value))return false;
  try{encodeURIComponent(value);return true;}catch{return false;}
}
/** @param {unknown} value */
function id(value){return typeof value==='number'&&Number.isSafeInteger(value)&&value>=0&&value<=2147483647;}
/** 同步 Script 不产生 Promise；Node 只串行推进同一套复验。
 * @param {any} value @param {(value:any)=>any} next */
function chain(value,next){return value&&typeof value.then==='function'?value.then(next):next(value);}
/** @param {unknown} raw @returns {{profile:string,timeoutMs:number}} */
export function routeInput(raw){
  if(!raw||typeof raw!=='object'||Array.isArray(raw)||Reflect.ownKeys(raw).some(k=>typeof k!=='string'||!['profile','timeoutMs'].includes(k)))throw fault('invalid_input','script.parameters');
  const {profile,timeoutMs=10000}=/** @type {any} */(raw);
  if(!identity(profile)||!Number.isInteger(timeoutMs)||timeoutMs<1||timeoutMs>60000)throw fault('invalid_input','script.parameters');
  return Object.freeze({profile,timeoutMs});
}
/** @param {any} browser */
function port(browser){if(typeof browser?.profiles!=='function'||typeof browser?.call!=='function')throw fault('browser_unavailable','browser.profiles');}
/** @param {any} profiles @param {string} profile @param {string} [sessionId] */
function session(profiles,profile,sessionId){
  if(!Array.isArray(profiles))throw fault('invalid_response','browser.profiles');
  const matches=profiles.filter(p=>p?.browser_instance_id===profile);
  if(matches.length!==1)throw fault(matches.length?'ambiguous_profile':'profile_unavailable','browser.profiles');
  if(!identity(matches[0].session_id))throw fault('invalid_response','browser.profiles');
  if(sessionId!==undefined&&matches[0].session_id!==sessionId)throw fault('session_changed','browser.profiles');
  return matches[0].session_id;
}
/** @param {any} window @param {number|undefined} expected */
function normalWindow(window,expected){
  if(!window||!id(window.id))throw fault('invalid_response','windows.get');
  if(window.type!=='normal'||expected!==undefined&&window.id!==expected)throw fault('target_changed','windows.get');
  return window.id;
}
/** @param {any} window @param {number} windowId */
function activeTab(window,windowId){
  if(!Array.isArray(window.tabs))throw fault('invalid_response','windows.get');
  const seen=new Set();
  for(const tab of window.tabs){
    if(!tab||!id(tab.id)||tab.windowId!==windowId||seen.has(tab.id)||typeof tab.active!=='boolean')throw fault('invalid_response','windows.get');
    seen.add(tab.id);
  }
  const active=window.tabs.filter(/** @param {any} tab */tab=>tab.active===true);
  if(active.length!==1)throw fault('ambiguous_tab','windows.get');
  return active[0].id;
}
/** 仅从明确 profile 读取最近普通窗口；不从前台 HWND、其他 profile 或 currentWindow 回退。
 * @param {any} browser @param {unknown} raw @param {{activeTab?:boolean,check?:()=>void}} [settings]
 * @returns {WindowRoute|Promise<WindowRoute>} */
export function resolveRecentWindow(browser,raw,settings={}){
  const input=routeInput(raw);port(browser);
  const includeActive=settings.activeTab===true;
  const check=settings.check??(()=>{});
  check();
  return chain(browser.profiles({timeoutMs:input.timeoutMs}),profiles=>{
    check();const sessionId=session(profiles,input.profile);
    const options={profile:input.profile,timeoutMs:input.timeoutMs,expectedSessionId:sessionId};
    return chain(browser.call('windows.getLastFocused',[{windowTypes:['normal']}],options),recent=>{
      check();const windowId=normalWindow(recent,undefined);
      return chain(browser.call('windows.get',[windowId,...(includeActive?[{populate:true}]:[])],options),window=>{
        check();normalWindow(window,windowId);
        const tabId=includeActive?activeTab(window,windowId):undefined;
        return chain(browser.profiles({timeoutMs:input.timeoutMs}),latest=>{
          check();session(latest,input.profile,sessionId);
          return Object.freeze({...input,sessionId,windowId,...(tabId===undefined?{}:{tabId})});
        });
      });
    });
  });
}
/** 复验失败发生于写调用之前，即使只读 RPC 报 unknown 也不能把该次写调用算作已派发。
 * @param {any} error */
function verificationFailure(error){return fault(typeof error?.code==='string'&&/^[a-z_]{1,64}$/.test(error.code)?error.code:'route_verification_failed',typeof error?.method==='string'?error.method:'browser.route');}
/** @param {any} browser @param {WindowRoute} captured @param {()=>void} [check] */
export function fixedWindowBrowser(browser,captured,check=()=>{}){
  port(browser);
  const {profile,timeoutMs}=routeInput({profile:captured?.profile,timeoutMs:captured?.timeoutMs});
  if(!identity(captured?.sessionId)||!id(captured?.windowId))throw fault('invalid_input','browser.route');
  const route=Object.freeze({profile,timeoutMs,sessionId:captured.sessionId,windowId:captured.windowId});
  const options=Object.freeze({profile,timeoutMs,expectedSessionId:route.sessionId});
  const profiles=(supplied={})=>{
    if(!supplied||typeof supplied!=='object'||Array.isArray(supplied)||Reflect.ownKeys(supplied).some(k=>typeof k!=='string'||!['profile','timeoutMs'].includes(k))||/** @type {any} */(supplied).profile!==undefined&&/** @type {any} */(supplied).profile!==profile||/** @type {any} */(supplied).timeoutMs!==undefined&&/** @type {any} */(supplied).timeoutMs!==timeoutMs)throw fault('invalid_input','browser.profiles');
    check();return chain(browser.profiles({timeoutMs}),value=>{check();session(value,profile,route.sessionId);return value;});};
  const verify=()=>chain(profiles(),()=>chain(browser.call('windows.get',[route.windowId],options),window=>{
    check();normalWindow(window,route.windowId);return profiles();
  }));
  return Object.freeze({profiles,
    /** @param {string} method @param {any[]} [args] @param {any} [supplied] */
    call(method,args=[],supplied={}){
      check();
      if(!supplied||typeof supplied!=='object'||Array.isArray(supplied)||Reflect.ownKeys(supplied).some(k=>typeof k!=='string'||!['profile','timeoutMs'].includes(k)))throw fault('invalid_input','browser.route');
      if(!['windows.get','tabs.get','tabs.create','tabs.duplicate','tabs.update','windows.update'].includes(method))throw fault('unsupported_api','browser.route');
      if(supplied.profile!==profile||supplied.timeoutMs!==undefined&&supplied.timeoutMs!==timeoutMs)throw fault('target_changed','browser.route');
      // 工作流的窗口参数必须与已冻结的路由一致；标签身份仍由原工作流读取并核验。
      if((method==='windows.get'||method==='windows.update')&&args[0]!==route.windowId||method==='tabs.create'&&args[0]?.windowId!==route.windowId)throw fault('target_changed','browser.route');
      const invoke=()=>{check();return browser.call(method,args,options);};
      if(!['tabs.create','tabs.duplicate','tabs.update','windows.update'].includes(method))return invoke();
      let guard;
      try{guard=verify();}catch(error){throw verificationFailure(error);}
      // broker原子核对期望session并固定该连接；窗口/标签仍可能在复验后变化。
      if(guard&&typeof guard.then==='function')return guard.then(invoke,(/** @type {unknown} */ error)=>{throw verificationFailure(error);});
      return invoke();
    }
  });
}

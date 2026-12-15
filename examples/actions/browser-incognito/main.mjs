// 只在浏览器前台运行。每次调用固定扩展会话，不把网址放进动作结果。
function fail(code, message) {
  throw Object.assign(new Error(message), { code, effectState: 'not_started' });
}

function validId(id) {
  return Number.isSafeInteger(id) && id >= 0 && id <= 2147483647;
}

function selectWindow(browser, profile) {
  const profiles = browser.profiles();
  if (!Array.isArray(profiles) || profiles.some(p => !p)) fail('invalid_response', '浏览器连接列表无效。');
  const candidates = profiles.filter(p => profile === undefined || p.browser_instance_id === profile);
  if (!candidates.length) fail('profile_unavailable', '请连接 OmniTrigger Browser。');
  if (new Set(candidates.map(p => p.browser_instance_id)).size !== candidates.length) {
    fail('ambiguous_profile', '浏览器配置身份重复。');
  }
  let selected;
  for (const { browser_instance_id, session_id } of candidates) {
    if (typeof browser_instance_id !== 'string' || !browser_instance_id ||
        typeof session_id !== 'string' || !session_id) {
      fail('invalid_response', '浏览器连接缺少会话身份。');
    }
    let options = { profile: browser_instance_id, expectedSessionId: session_id };
    const call = (method, ...args) => {
      if (!options.expectedSessionId) {
        const latest = browser.profiles().filter(p => p.browser_instance_id === browser_instance_id);
        if (latest.length !== 1 || latest[0].session_id !== session_id) {
          fail('session_changed', '浏览器已重新连接，请重新触发。');
        }
      }
      return browser.call(method, args, options);
    };
    // 不带 populate，避免读取其他标签页的网址。
    const listWindows = () => call('windows.getAll', { windowTypes: ['normal'] });
    let windows;
    try {
      windows = listWindows();
    } catch (error) {
      // 老版轻量宿主在发送前拒绝会话选项。只对首次只读查询兼容，写操作从不重试。
      if (error?.code !== 'invalid_input' || error.effectState !== 'not_started' ||
          error.method !== 'windows.getAll') throw error;
      options = { profile: browser_instance_id };
      windows = listWindows();
    }
    if (!Array.isArray(windows) || windows.some(w => !validId(w?.id) ||
        typeof w.incognito !== 'boolean' || typeof w.focused !== 'boolean') ||
        new Set(windows.map(w => w.id)).size !== windows.length) {
      fail('invalid_response', '浏览器返回了无效的窗口列表。');
    }
    for (const source of windows.filter(w => w.type === 'normal' && w.focused)) {
      if (selected) fail('ambiguous_window', '无法唯一确定前台浏览器窗口。');
      const targets = windows.filter(w => w.type === 'normal' && w.incognito);
      const target = targets.find(w => w.state !== 'minimized') ?? targets[0];
      selected = { source, target, call };
    }
  }
  if (!selected) fail('no_focused_window', '请在 Chrome 网页处于前台时触发。');
  return selected;
}

function activeTab(call, windowId) {
  const tabs = call('tabs.query', { windowId, active: true });
  if (!Array.isArray(tabs) || tabs.length !== 1 || !validId(tabs[0]?.id) ||
      tabs[0].windowId !== windowId || tabs[0].active !== true || tabs[0].incognito !== false) {
    fail('target_changed', '无法确认当前标签页。');
  }
  const url = tabs[0].pendingUrl || tabs[0].url;
  if (!url) fail('permission_required', '请将 OmniTrigger Browser 更新至 0.1.5 或更高版本并允许读取标签页。');
  // Chrome 提供已序列化的网址。只接受网页，拒绝内置页和带登录凭据的地址。
  if (typeof url !== 'string' || !/^https?:\/\/[^/?#@\\\s]+(?:[/?#]|$)/i.test(url) ||
      /[\u0000-\u0020\u007f\\]/.test(url)) {
    fail('unsupported_url', '只能打开不含用户名和密码的 HTTP 或 HTTPS 网页。');
  }
  return { id: tabs[0].id, url };
}

export function main(ctx) {
  const input = ctx.input;
  if (!input || typeof input !== 'object' || Array.isArray(input) ||
      Object.keys(input).some(key => key !== 'profile') ||
      (input.profile !== undefined && (typeof input.profile !== 'string' || !input.profile.trim()))) {
    fail('invalid_input', '默认参数为 {}，也可以指定 profile。');
  }
  const { source, target, call } = selectWindow(ctx.browser, input.profile);
  if (source.incognito) return { status: 'completed', disposition: 'already_incognito' };
  const tab = activeTab(call, source.id);
  if (target) {
    const destination = call('windows.get', target.id);
    if (destination?.id !== target.id || destination.incognito !== true || destination.type !== 'normal') {
      fail('target_changed', '原无痕窗口已不可用。');
    }
  }
  const current = call('windows.get', source.id);
  if (current?.id !== source.id || current.focused !== true || current.incognito !== false ||
      current.type !== 'normal') fail('target_changed', '触发后浏览器窗口发生了变化。');
  const confirmed = activeTab(call, source.id);
  if (confirmed.id !== tab.id || confirmed.url !== tab.url) {
    fail('target_changed', '触发后标签页或网址发生了变化。');
  }

  // 创建只派发一次。无痕访问关闭时，Chrome 可以成功打开窗口但不返回身份。
  if (!target) {
    const created = call('windows.create', { url: tab.url, incognito: true, focused: true, type: 'normal' });
    if (created == null) return { status: 'requested', disposition: 'unconfirmed' };
    if (!validId(created.id) || created.id === source.id || created.incognito !== true ||
        created.type !== 'normal' || created.focused !== true) {
      return { status: 'partial', error: 'window_unconfirmed' };
    }
    return { status: 'completed', disposition: 'created', windowId: created.id };
  }

  const opened = call('tabs.create', { windowId: target.id, url: tab.url, active: true });
  if (!validId(opened?.id) || opened.id === tab.id || opened.windowId !== target.id ||
      opened.incognito !== true || opened.active !== true) {
    return { status: 'partial', error: 'tab_unconfirmed' };
  }
  const result = { disposition: 'reused', windowId: target.id, tabId: opened.id };
  try {
    const focused = call('windows.update', target.id, { focused: true });
    if (focused?.id === target.id && focused.incognito === true && focused.focused === true) {
      return { ...result, status: 'completed' };
    }
  } catch (error) {
    // 已经打开标签页，不能因聚焦失败而重新打开。
    return { ...result, status: 'partial', error: error?.code || 'focus_unconfirmed' };
  }
  return { ...result, status: 'partial', error: 'focus_unconfirmed' };
}

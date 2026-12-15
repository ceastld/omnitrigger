import test from 'node:test';
import assert from 'node:assert/strict';
import { main } from '../examples/actions/browser-incognito/main.mjs';

const source = { id: 1, type: 'normal', focused: true, incognito: false };
const target = { id: 2, type: 'normal', focused: false, incognito: true };
const url = 'https://example.test/p?a=1&b=2#section';
const tab = { id: 3, windowId: source.id, incognito: false, active: true, url };
const profile = { browser_instance_id: 'work', session_id: 'active' };
const opened = { id: 4, windowId: target.id, incognito: true, active: true };

function fixture({ windows = [source], profiles = () => [profile], replies = {}, input = {} } = {}) {
  const writes = [];
  const browser = {
    profiles,
    call(method, args, options) {
      if (['windows.create', 'tabs.create', 'windows.update'].includes(method)) {
        writes.push({ method, args, options });
      }
      if (Object.hasOwn(replies, method)) return replies[method](...args);
      switch (method) {
        case 'windows.getAll': assert.deepEqual(args, [{ windowTypes: ['normal'] }]); return windows;
        case 'windows.get': return windows.find(w => w.id === args[0]);
        case 'tabs.query': assert.deepEqual(args, [{ windowId: 1, active: true }]); return [tab];
        case 'windows.create': return { ...target, focused: true };
        case 'tabs.create': return opened;
        case 'windows.update': return { ...target, focused: true };
        default: assert.fail(method);
      }
    },
  };
  return { writes, browser, run: () => main({ browser, input }) };
}

const options = { profile: 'work', expectedSessionId: 'active' };
test('保留来源页和完整网址，只在唯一前台配置创建一次无痕窗口，结果不含网址', () => {
  const f = fixture({ profiles: () => [{ ...profile, browser_instance_id: 'idle' }, profile] });
  const call = f.browser.call;
  f.browser.call = (method, args, opts) => opts.profile === 'idle' ? [] : call(method, args, opts);
  assert.deepEqual(f.run(), { status: 'completed', disposition: 'created', windowId: 2 });
  assert.deepEqual(f.writes, [{ method: 'windows.create', args: [{ url, incognito: true, focused: true, type: 'normal' }], options }]);
});

test('复用未最小化的无痕窗口，排除弹窗和普通窗口，先开标签再聚焦', () => {
  const windows = [source, { ...target, id: 7, type: 'popup' }, { ...target, id: 8, state: 'minimized' }, target];
  const f = fixture({ windows, replies: { 'tabs.query': () => [{ ...tab, pendingUrl: url + '2' }] } });
  assert.deepEqual(f.run(), { status: 'completed', disposition: 'reused', tabId: 4, windowId: 2 });
  assert.deepEqual(f.writes, [
    { method: 'tabs.create', args: [{ url: url + '2', windowId: 2, active: true }], options },
    { method: 'windows.update', args: [2, { focused: true }], options },
  ]);
});

test('来源已经是无痕窗口时不重开，不读取无痕网址', () => {
  const f = fixture({ windows: [{ ...target, focused: true }], replies: { 'tabs.query': () => assert.fail() } });
  assert.equal(f.run().disposition, 'already_incognito');
  assert.deepEqual(f.writes, []);
});

test('没有前台、前台歧义、无权限、不可用网址、目标或来源变化时停止', () => {
  let queries = 0;
  for (const [config, code] of [
    [{ input: { profile: 'absent' } }, 'profile_unavailable'],
    [{ input: { url } }, 'invalid_input'],
    [{ windows: [{ ...source, focused: false }] }, 'no_focused_window'],
    [{ windows: [source, { ...source, id: 7 }] }, 'ambiguous_window'],
    [{ replies: { 'tabs.query': () => [tab, tab] } }, 'target_changed'],
    [{ replies: { 'tabs.query': () => [{ ...tab, url: undefined }] } }, 'permission_required'],
    ...['chrome://settings/', 'file:///a', 'javascript:alert(1)', 'https://user:pass@example.test/']
      .map(url => [{ replies: { 'tabs.query': () => [{ ...tab, url }] } }, 'unsupported_url']),
    [{ replies: { 'tabs.query': () => [++queries === 1 ? tab : { ...tab, url: url + 'x' }] } }, 'target_changed'],
    [{ replies: { 'windows.get': () => ({ ...source, focused: false }) } }, 'target_changed'],
    [{ windows: [source, target], replies: { 'windows.get': () => ({ ...target, incognito: false }) } }, 'target_changed'],
  ]) {
    const f = fixture(config);
    assert.throws(f.run, { code, effectState: 'not_started' });
    assert.deepEqual(f.writes, []);
  }
});

test('无窗口回执、断线或聚焦失败都不重复派发', () => {
  const unknown = () => { throw Object.assign(new Error('断线'), { code: 'disconnected', effectState: 'unknown' }); };
  for (const reply of [undefined, null]) {
    const f = fixture({ replies: { 'windows.create': () => reply } });
    assert.equal(f.run().status, 'requested');
    assert.equal(f.writes.length, 1);
  }
  const failed = fixture({ replies: { 'windows.create': unknown } });
  assert.throws(failed.run, { code: 'disconnected' });
  assert.equal(failed.writes.length, 1);
  const wrong = fixture({ windows: [source, target], replies: { 'tabs.create': () => ({ ...opened, incognito: false }) } });
  assert.equal(wrong.run().status, 'partial');
  assert.equal(wrong.writes.length, 1);
  const partial = fixture({ windows: [source, target], replies: { 'windows.update': unknown } });
  assert.deepEqual(partial.run(), { status: 'partial', error: 'disconnected', disposition: 'reused', windowId: 2, tabId: 4 });
  assert.equal(partial.writes.length, 2);
});

test('旧宿主仅在首次只读参数被拒绝时兼容，写入前发现会话已换则停止', () => {
  for (const changed of [false, true]) {
    let reads = 0;
    const f = fixture({ profiles: () => [changed && reads >= 2 ? { ...profile, session_id: 'new' } : profile],
      replies: { 'tabs.query': () => { reads++; return [tab]; } } });
    const call = f.browser.call;
    f.browser.call = (method, args, opts) => {
      if (opts.expectedSessionId) throw Object.assign(new Error(), { code: 'invalid_input', method, effectState: 'not_started' });
      return call(method, args, opts);
    };
    if (changed) {
      assert.throws(f.run, { code: 'session_changed' });
      assert.deepEqual(f.writes, []);
    } else {
      assert.equal(f.run().disposition, 'created');
      assert.deepEqual(f.writes[0].options, { profile: 'work' });
    }
  }
});

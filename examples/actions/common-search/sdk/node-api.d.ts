/** 宿主已核对 PNG 头、长度、SHA-256；只确认文件，不代表历史或吸附完成。
 * 引用在创建它的应用进程内有效；显式 release 仅释放 PNG，会话设置目录保留。 */
export type RaiShotFileImage = Readonly<{path:string;fileName:'image.png';format:'png';width:number;height:number;byteLength:string;sha256:string}>;
export type RaiShotFileResult = Readonly<{
  requestId:string;completionScope:'png_file_only';automaticClipboardWritten:false;automaticHistoryAdded:false;
  sourceBusinessComplete:false;sourceAutoAdsorbVerified:false;retention:'caller_owned_until_explicit_release';retryAllowed:false;
} & (
  {status:'completed';image:RaiShotFileImage;errorCode:null;imageEffectState:'confirmed';artifactVerified:true;warningCode:null|'worker_cleanup_failed'} |
  {status:'cancelled'|'failed';image:null;errorCode:string;imageEffectState:'not_started'|'unknown';artifactVerified:false;warningCode:null}
)>;
export type RaiShotFileRelease = Readonly<{released:true;requestId:string;scope:'owned_png_file';sessionDirectoryRetained:true}>;
export type PointingRootHandoffOptions=Readonly<{validForMs:number;confirmTimeoutMs:number}>;
/** requested仅表示请求发生；只有接纳且及时确认才给出现有CapturedTarget，失败不重试。 */
export type PointingRootHandoffResult=
  |Readonly<{requested:true;requestAccepted:true;foregroundConfirmed:true;target:CapturedTarget;reason:null;effectState:'unknown'}>
  |Readonly<{requested:true;requestAccepted:false;foregroundConfirmed:boolean;target:null;reason:'os_rejected';effectState:'unknown'}>
  |Readonly<{requested:true;requestAccepted:true;foregroundConfirmed:false;target:null;reason:'confirmation_timeout';effectState:'unknown'}>;

/** 调用时观察身份，不是CapturedTarget输入租约，不含任何写入方法。 */
export type PointingWindowIdentity=Readonly<{window_handle:string;process_id:number;thread_id:number;process_created_file_time:string}>;
export type PointingRootObservation=Readonly<{
  sampledAt:'call-time';coordinateSpace:'physical-screen';point:Readonly<{x:number;y:number}>;
  inputSource:Readonly<{kind:'polled-pointer';injected:null;selfInjected:null}>;
  pointingWindow:PointingWindowIdentity;rootWindow:PointingWindowIdentity;
}>;

declare const raiShotResidentBrand: unique symbol;
export type RaiShotResident = Readonly<{readonly [raiShotResidentBrand]:true;window_handle:string;process_id:number;thread_id:number;process_created_file_time:string;expires_at_unix_ms:number}>;
/** 无环境类型时的取消观察接口；不声明浏览器或Node环境全局。 */
interface CancellationObserverSignal {
  readonly aborted: boolean;
  readonly reason: unknown;
  throwIfAborted(): void;
  onabort: CancellationObserverCallback | null;
  addEventListener(type: 'abort', listener: CancellationObserverListener | null,
    options?: boolean | {capture?: boolean; once?: boolean; passive?: boolean}): void;
  removeEventListener(type: 'abort', listener: CancellationObserverListener | null,
    options?: boolean | {capture?: boolean}): void;
}
interface CancellationObserverEvent {
  readonly type: 'abort';
  readonly target: CancellationObserverSignal | null;
  readonly currentTarget: CancellationObserverSignal | null;
}
type CancellationObserverCallback =
  (this: CancellationObserverSignal, event: CancellationObserverEvent) => void;
type CancellationObserverListener = CancellationObserverCallback
  | {handleEvent(event: CancellationObserverEvent): void};

/** 作者已配置原生环境声明时保留AbortSignal兼容性；此类型本身不加载环境库。 */
export type ActionCancellationSignal = typeof globalThis extends {
  AbortSignal: {prototype: infer Signal};
} ? Signal : CancellationObserverSignal;
export type ActionCancellationCallback = NonNullable<ActionCancellationSignal['onabort']>;
export type ActionCancellationEvent = Parameters<ActionCancellationCallback>[0];
export type ActionCancellationListener = ActionCancellationCallback
  | {handleEvent(event: ActionCancellationEvent): void};

export type ExplorerContextSnapshot = Readonly<{currentDirectory:string|null;selectedPaths:readonly string[]}>;
export type SelectionTextSnapshot = Readonly<{text:string;truncated:boolean}>;
declare const capturedTargetBrand: unique symbol;
export type CapturedTarget = Readonly<{
  capture_id:number;
  context:Readonly<{
    window_handle:string;
    process_id:number;
    thread_id:number;
    process_created_file_time:string;
    expires_at_unix_ms:number;
  }>;
  [capturedTargetBrand]:true;
}>;
export interface CaptureForegroundOptions {
  expectedProcessId:number;
  expectedProcessCreatedFileTime:string;
  validForMs:number;
}

export interface VolumeAdjustOptions {
  /** 非零整数，-100至100个百分点；运行时校验范围。 */
  deltaPercent:number;
}
/** 默认多媒体输出端点；独立读回不保证与请求相同，不返回设备标识。 */
export type VolumeAdjustResult = {
  effectState:'unknown';
  previousPercent:number;
  requestedPercent:number;
  currentPercent:number;
};

export interface BrightnessStepOptions {
  direction:'up'|'down';
  strategy:'physical'|'wmi_first'|'physical_then_wmi';
}
export type BrightnessStepCode='initialization_failed'|'monitor_unavailable'|'ambiguous_monitor'
  |'brightness_unavailable'|'brightness_failed'|'brightness_unknown';
export type BrightnessStepNoWriteCode=Exclude<BrightnessStepCode,'brightness_unknown'>;
/** index是本次集合序号，数值范围仍由运行时校验。 */
export type BrightnessStepReadRejected={index:number;status:'read_rejected';previousRaw:null;requestedRaw:null;currentRaw:null;errorCode:BrightnessStepCode};
export type BrightnessStepUnchanged={index:number;status:'unchanged';previousRaw:number;requestedRaw:number;currentRaw:number;errorCode:null};
export type BrightnessStepNoWriteMember=BrightnessStepReadRejected|BrightnessStepUnchanged;
export type BrightnessStepMember=BrightnessStepNoWriteMember
  |{index:number;status:'set_unconfirmed'|'readback_unknown';previousRaw:number;requestedRaw:number;currentRaw:null;errorCode:BrightnessStepCode}
  |{index:number;status:'readback_different'|'confirmed';previousRaw:number;requestedRaw:number;currentRaw:number;errorCode:null};
export type BrightnessStepPhysical={members:BrightnessStepMember[];errorCode:null}
  |{members:[];errorCode:BrightnessStepCode};
export type BrightnessStepNoWritePhysical={members:BrightnessStepNoWriteMember[];errorCode:null}
  |{members:[];errorCode:BrightnessStepNoWriteCode};
export type BrightnessStepWmiFailure={status:'failed';previousPercent:null;requestedPercent:null;currentPercent:null;errorCode:BrightnessStepCode};
export type BrightnessStepWmiNoWrite={status:'zero_skipped'|'no_eligible_level';previousPercent:number;requestedPercent:null;currentPercent:number;errorCode:null}
  |(Omit<BrightnessStepWmiFailure,'errorCode'>&{errorCode:BrightnessStepNoWriteCode});
export type BrightnessStepWmi=BrightnessStepWmiNoWrite|BrightnessStepWmiFailure
  |{status:'set';previousPercent:number;requestedPercent:number;currentPercent:number;errorCode:null};
type BrightnessStepStrategies<P,W>=
  |{strategy:'physical';physical:P;wmi:null}
  |{strategy:'wmi_first';physical:null;wmi:W}
  |{strategy:'physical_then_wmi';physical:P;wmi:W|null};
/** unknown为保守副作用状态；正常写入仍须检查逐项读回，取消不撤销设备变化。 */
export type BrightnessStepResult=
  |({effectState:'unknown'}&BrightnessStepStrategies<BrightnessStepPhysical,BrightnessStepWmi>)
  |({effectState:'not_started'}&BrightnessStepStrategies<BrightnessStepNoWritePhysical,BrightnessStepWmiNoWrite>);

/** Node 动作宿主 API v1。受信任的本地代码，与当前用户具有相同权限。 */
export interface BrowserOptions {
  /** browser_instance_id；省略时只接受恰好一个已连接 profile。 */
  profile?: string;
  /** 默认 10000，范围 1–60000；同时受动作总运行时限约束。 */
  timeoutMs?: number;
  /** 期望profiles()返回的session_id；旧broker不支持时明确拒绝，不降级或重试。仅call支持；不保证窗口/标签生命周期。 */
  expectedSessionId?: string;
}
/** 与原生 send_shortcut 配置共用字段、进程规范化和校验。 */
export interface ShortcutTiming {
  key_down_delay_ms?: number;
  process_overrides?: Record<string, number>;
}
export interface BrowserFault extends Error {
  code: string;
  method?: string;
  /** unknown 不能理解为操作失败或可以重试。 */
  effectState?: 'not_started' | 'unknown';
  requiredPermissions?: string[];
}
export interface DesktopFault extends Error {
  code: string;
  method?: 'mouse.left_down' | 'mouse.left_up' | 'target.info' | 'target.context' | 'keyboard.shortcut' | 'keyboard.sequence' | 'keyboard.text' | 'win32_edit.replace_selection' | 'selection.copy' | 'selection.copy_data' | 'clipboard.read' | 'clipboard.read_data' | 'clipboard.write' | 'window.action' | 'window.geometry' | 'window.set_rect' | 'pointer.state' | 'pointer.root' | 'target.handoff_pointing_root' | 'window.drag' | 'display.brightness_step' | 'audio.volume_adjust' | 'ui.choose' | 'ui.notify' | 'ui.open_history' | 'ui.toggle_history';
  /** 仅描述本次 API 调用，不表示脚本之前的步骤没有副作用。 */
  effectState: 'not_started' | 'unknown';
  /** 亮度取消/超时前可确认的匿名逐台进度；缺失不表示未作用，不可据此自动重试。 */
  brightnessReceipt?: BrightnessStepResult;
}
export interface ChoiceItem {
  /** 必填且唯一的稳定 ID，最多 128 个 UTF-16 单元；不返回显示序号。 */
  id: string;
  /** 单行非空文本，最多 256 个 UTF-16 单元。 */
  label: string;
  /** 单行说明，最多 512 个 UTF-16 单元。 */
  description?: string;
}
export interface ChooseOptions {
  /** 1–200 项；参数总量最多 32 KiB UTF-8 JSON，不接受额外字段。 */
  items: readonly ChoiceItem[];
  /** 默认“选择一项”，最多 128 个 UTF-16 单元。 */
  title?: string;
  /** 默认“搜索”，最多 128 个 UTF-16 单元。搜索匹配 ID、标签和说明。 */
  placeholder?: string;
  /** 默认 30000，范围 1–60000 毫秒；另受动作总运行时限约束。 */
  timeoutMs?: number;
}
export type ChooseResult = {status: 'selected'; id: string}
  | {status: 'cancelled'; reason: 'dismissed' | 'timeout'};
export interface NotifyOptions {
  /** 必填纯文本，非空白、有效 Unicode，最多 1024 个 UTF-16 单元；允许 CR/LF/Tab，其余控制字符拒绝。 */
  message: string;
  /** 默认 OmniTrigger；非空白单行有效 Unicode，最多 128 个 UTF-16 单元。 */
  title?: string;
  /** 默认 info。 */
  level?: 'info' | 'success' | 'warning' | 'error';
  /** 默认 topRight；相对于主显示器工作区。 */
  placement?: 'topRight' | 'bottomRight' | 'center';
  /** 默认 3000，整数 1000–30000 毫秒；返回不等待显示时长。 */
  durationMs?: number;
}
export type NotifyResult = {submitted: true};
/** readData()/auto 文本优先，包括空文本。sequenceNumber 为 u32，不证明数据生产者身份。
 * 文件路径仅是数据；不查询状态、不枚举或打开它们。
 */
export type ClipboardDataSnapshot = {kind: 'text'; text: string; sequenceNumber: number}
  | {kind: 'files'; paths: string[]; sequenceNumber: number};
export type SelectionDataSnapshot = ClipboardDataSnapshot & {changed: boolean};
export interface SelectionCopyOptions {
  /** 默认 auto 文本优先（含空文本）；text/files 只读取指定格式，缺失或无效均不回退。 */
  format?: 'auto' | 'text' | 'files';
  /** 序号等待预算，默认 600，整数 1–5000；不是所有 Win32 调用的硬期限。 */
  timeoutMs?: number;
  /** 默认 15，整数 1–1000，且不得超过 timeoutMs；不自动调整默认值。 */
  pollIntervalMs?: number;
  /** 序号等待后可选稳定等待，默认 30，整数 0–1000 毫秒。 */
  settleMs?: number;
  /** 默认 false；true 允许读取序号未变化的当前数据，并返回 changed=false。 */
  allowUnchanged?: boolean;
}
/** 非原子元数据快照；后续打开必须重新检查。 */
export type LocalPathStat = {kind: 'file' | 'directory' | 'missing' | 'other'};
export interface FileStatFault extends Error {
  code: 'invalid_input' | 'path_not_local' | 'path_unavailable' | 'access_denied' | 'fs_error' | 'fs_unavailable' | 'fs_busy' | 'cancelled' | 'timeout';
  method: 'fs.stat';
  /** 仅此只读调用无副作用，不代表脚本之前的步骤没有副作用。 */
  effectState: 'not_started';
}
export interface DirectoryReadOptions {
    maxEntries?: number;
    order?: 'name' | 'native';
    metadata?: boolean;
    entryType?: 'all' | 'file' | 'directory';
    searchPattern?: string;
    /** 显式Windows Find匹配；不等于现代.NET托管匹配。 */
    matchMode?: 'windows-find';
}
/** UTC字段为1601纪元FILETIME；LocalTicks为0001纪元本地DateTime。均为100ns十进制字符串，不转Number。 */
export type DirectoryMetadata = Readonly<{ordinal:number;attributes:number;
    creationTimeUtc100ns:string;lastAccessTimeUtc100ns:string;lastWriteTimeUtc100ns:string;
    creationTimeLocalTicks100ns:string;lastAccessTimeLocalTicks100ns:string;lastWriteTimeLocalTicks100ns:string;timeZoneKey:string}>;
export type LocalDirectoryMetadataResult = Readonly<{entries:ReadonlyArray<LocalDirectoryEntry & {readonly metadata:DirectoryMetadata}> ;complete:true}>;

export type LocalDirectoryEntry = Readonly<{
  name: string;
  /** 保留调用者的目录原文，仅在需要时追加反斜杠及子项名。 */
  path: string;
  kind: 'file' | 'directory' | 'other' | 'unavailable';
  reason: null | 'reparse_point' | 'cloud_placeholder' | 'cloud_path' | 'unsupported_name';
}>;
export type LocalDirectoryResult = Readonly<{entries: ReadonlyArray<LocalDirectoryEntry>; complete: true}>;
export interface DirectoryReadFault extends Error {
  code: 'invalid_input' | 'path_not_local' | 'path_unavailable' | 'path_missing' | 'not_directory' | 'access_denied'
    | 'directory_too_large' | 'directory_changed' | 'fs_error' | 'fs_unavailable' | 'fs_busy' | 'cancelled' | 'timeout';
  method: 'fs.read_directory';
  effectState: 'not_started';
}

export interface BrowserApi {
  profiles(options?: Pick<BrowserOptions, 'timeoutMs'>): Promise<Array<{
    browser_instance_id: string;
    session_id: string;
    name: string;
    [key: string]: unknown;
  }>>;
  /** 方法不带 chrome. 前缀；参数为 JSON 数组。undefined 与 null 保持区别。 */
  call<T = unknown>(method: string, args?: unknown[], options?: BrowserOptions): Promise<T>;
  /** 与call共用真正的异步派发、取消和并发限制。 */
  callAsync<T = unknown>(method: string, args?: unknown[], options?: BrowserOptions): Promise<T>;
  /** 与profiles共用真正的异步派发。 */
  profilesAsync(options?: Pick<BrowserOptions, 'timeoutMs'>): Promise<Array<{
    browser_instance_id: string;
    session_id: string;
    name: string;
    [key: string]: unknown;
  }>>;
  /** 动态远程 Proxy，例如 await ctx.browser.chrome.bookmarks.getTree()。选项请使用 call。 */
  chrome: any;
}

/** 打开成功只表示系统接纳，不证明外部程序或网页加载完成。 */
export type OpenResult = {submitted: true};
export interface OpenFault extends Error {
  code: 'invalid_input' | 'open_failed' | 'open_unavailable' | 'open_busy' | 'cancelled' | 'timeout'
    | 'invalid_response' | 'native_bridge_unavailable' | 'native_bridge_failed' | 'native_call_limit' | 'pending_open';
  method: 'system.open';
  /** unknown不可当作未打开或允许重试；只描述该次API。 */
  effectState: 'not_started' | 'unknown';
}
export interface OpenFileInParentFault extends Error {
  code: OpenFault['code'] | 'path_not_local' | 'path_unavailable' | 'access_denied' | 'fs_error'
    | 'open_file_required' | 'open_directory_required';
  method: 'system.open_file_in_parent';
  effectState: 'not_started' | 'unknown';
}
/** 物理屏幕像素；右/下边界为left+width/top+height，不含该边界像素。 */
export type WindowRect = Readonly<{left:number;top:number;width:number;height:number}>;
export type WindowGeometry = Readonly<{coordinateSpace:'physical-screen';/** 原始类名1–255 UTF-16单元，随同目标/Lease复验；匹配属于调用方业务。 */className:string;outerRect:WindowRect;visibleFrameRect:WindowRect;
  monitorRect:WindowRect;workArea:WindowRect;primaryScreen:Readonly<{width:number;height:number}>;windowDpi:number;maximized:boolean}>;

export type PointerButtonState='down'|'not_down_or_unavailable';
export type PointerState=Readonly<{coordinateSpace:'physical-screen';x:number;y:number;buttons:Readonly<{left:PointerButtonState;right:PointerButtonState;middle:PointerButtonState}>;inputSource:Readonly<{kind:'polled-key-state';injected:null;selfInjected:null}>}>;
export type WindowDragOptions=Readonly<{mode:'move'|'resize';button:'left'|'right'|'middle';maxDurationMs:number;maxUpdates:number;
  /** 首次delta的前一物理屏幕坐标；不代替当前按钮/身份/取消/期限采样。 */
  initialPointer?:Readonly<{x:number;y:number}>;
  snap?:Readonly<{bounds:WindowRect;distance:number;waitMs:number;initialElapsedMs:number}>|null}>;
export type WindowDragStopped=Readonly<{stopped:true;reason:'button_not_down_or_unavailable'|'duration_limit'|'update_limit';acceptedUpdates:number;pollSamples:number;effectState:'not_started'|'unknown';dragCompleted:false}>;

export interface StopOtherInstancesFault extends Error {
  code:'invalid_input'|'actions_unavailable'|'actions_busy'|'actions_call_limit'|'action_inactive'|'action_policy_conflict'|'action_busy'|'stop_timeout'|'timeout'|'cancelled'|'invalid_response'|'actions_failed';
  method:'actions.stop_other_instances';
  effectState:'not_started'|'unknown';
}
export type StopOtherInstancesResult = Readonly<{stoppedCount:0;effectState:'not_started'} | {stoppedCount:1|2|3;effectState:'unknown'}>;
export type ActionStateJson = null | boolean | number | string | ActionStateJson[] | {[key:string]:ActionStateJson};
export type ActionStateEntry = Readonly<{present:false} | {present:true;value:ActionStateJson}>;
export type ActionStateSnapshot = Readonly<{revision:string;entry:ActionStateEntry}>;
export type ActionStateCas = Readonly<{status:'committed'|'conflict';current:ActionStateSnapshot}>;
export interface ActionStateFault extends Error {
  code:'invalid_input'|'state_unavailable'|'state_busy'|'state_limit'|'state_corrupt'|'state_storage_changed'|'state_io'|'state_failed'|'action_inactive'|'cancelled'|'timeout'|'invalid_response';
  method:'state.read'|'state.compare_and_swap';
  effectState:'not_started'|'unknown';
}
export interface ActionStateApi {
  /** 仅当前真实package/action；missing不补默认。session重启清空，durable需应用显式宿主。 */
  read(area:'session'|'durable',key:string): Promise<ActionStateSnapshot>;
  /** 小JSON，值<=16KiB，深度<=8，每区域最多64键；冲突不重试。 */
  compareAndSwap(area:'session'|'durable',key:string,expectedRevision:string,next:ActionStateEntry): Promise<ActionStateCas>;
}

export interface ActionContext {
  state: ActionStateApi;
  /** 只操作当前服务作用域内同包同动作其他调用，排除自身；须await。 */
  actions: {stopOtherInstances(options?: {timeoutMs?:number}): Promise<StopOtherInstancesResult>};

  apiVersion: 1;
  input: Record<string, any>;
  invocation: Readonly<{invocation_id: string; binding_id: string}>;
  packageRoot: string;
  /** 通过应用已有Rust适配请求系统默认程序打开目标；须await。
   * 只接受一个字符串，http/https/mailto/about或本地盘符绝对路径，最多32766 UTF-16。
   * 不接收程序、参数、verb或选项，不搜索PATH、不回退run/start、不自动重试。
   * 单次系统调用不可强制抢占，迟到或无法确认的结果为unknown。 */
  open(target: string): Promise<OpenResult>;
  /** 普通本地文件；沿本机桥复验目标/父目录，以父目录作工作目录单次提交，须 await。
   * 不接收目录/参数/verb选项；无桥接明确拒绝，不回退open或process.start。
   * 成功仅确认系统接纳，错误unknown不允许据此重试。 */
  openFileInParent(target: string): Promise<OpenResult>;
  signal: ActionCancellationSignal;
  delay(milliseconds: number): Promise<void>;
  fs: {
    /** 普通盘符绝对路径，1–32767 UTF-16 单元；只查固定本地物理盘元数据。
     * 不打开内容或枚举目录；拒绝链接、占位及云盘路径，无本机宿主为 fs_unavailable。
     * 缺失目标/祖先返回 missing；访问拒绝和其他错误抛错，不能当作 missing。
     * 词法预检不替代平台复验。单调用内并发返回 fs_busy，传输限时 5 秒且不重试。
     */
    stat(path: string): Promise<LocalPathStat>;
    /** Windows完整字符串逻辑排序；不读取文件/目录，不需要前台目标。仅接受普通无洞/访问器/额外属性数组。
     * 最多1024项、每项32767 UTF-16，{paths} UTF-8 JSON最多64KiB；保留空串、NUL、重复和相对文本。
     * 顺序由当前Windows原生比较及宿主算法决定，不做JS近似排序；非Windows/无桥接为fs_unavailable。
     * 返回冻结副本，不修改输入；纯字符串能力fs.sort_logical_paths.v1。 */
    sortLogicalPaths(paths: readonly string[]): Promise<readonly string[]>;
    /** 直接子项，默认 128、最多 1024；回执最多 64 KiB，超限整次拒绝。
     * 不递归、不跟随链接、不读取内容；complete 只表示读到枚举末尾，不是原子快照。
     * 使用与 stat 相同的本地路径守卫。OS 调用不能硬性抢占；迟到结果丢弃。 */
    readDirectory(path: string, options: DirectoryReadOptions & {metadata:true}): Promise<LocalDirectoryMetadataResult>;
    readDirectory(path: string, options?: DirectoryReadOptions): Promise<LocalDirectoryResult>;
  };
  process: {
    run(program: string, args?: string[], options?: {cwd?: string; allowNonZero?: boolean}): Promise<{code: number; stdout: string; stderr: string}>;
    /** 通过应用原生桥严格采集；Windows私有Job、有效UTF8、stdout/stderr合计64KiB。
     * 不回退run；无桥接/非Windows明确拒绝，取消/超时不返回部分输出。 */
    capture(program: string, args?: string[], options?: {timeoutMs?: number; allowNonZero?: boolean; cwd?: string}): Promise<{code: number; stdout: string; stderr: string}>;
    /** windowsHide 默认 true；false 只取消 Windows 隐藏请求，不保证窗口显示或激活。PID 不代表界面就绪。 */
    start(program: string, args?: string[], options?: {cwd?: string; windowsHide?: boolean}): Promise<{pid: number}>;
  };
  browser: BrowserApi;
  ui: {
    /** 更新本次动作自己的版本提示；默认列内文字；topRight为右上角绿色透明底角标，均1–16 UTF-16单位。生命周期沿用有限结果历史。回执确认模型已更新并请求刷新，不表示动作成功或像素已呈现。 */
    setActionHint(options: {text: string; placement?: 'inline' | 'topRight'}): Promise<{updated: true}>;
    /** 只确认创建独立历史窗；动作结束后仍存活，关闭仅停止该窗自己的采集。无UI为ui_unavailable。 */
    openHistory(): Promise<{opened: true}>;
    /** 无窗用本次Host原目标创建；已有窗仅关闭本窗，确认自身采集停止并移除后才返回closed。
     * chooser或未完成关闭为ui_busy；关闭不需要新目标；无UI为ui_unavailable。
     * 创建/关闭开始后取消或超时为unknown，不自动重试，也不停止主窗采集。 */
    toggleHistory(): Promise<{opened: true} | {closed: true}>;
    /** 需要应用界面；仅确认已接纳并创建通知请求，不证明用户已读。
     * 不激活窗口，纯文本显示；已有通知返回 ui_busy，不排队或覆盖。
     * await 只等创建回执；脚本正常结束后通知按时长存活，应用退出收尾。
     */
    notify(options: NotifyOptions): Promise<NotifyResult>;
    /** 需要应用界面。↑↓/Enter 或点击选择，Esc/关闭取消；动作取消和宿主退出抛错。
     * 后续输入仍核验本次提交的原目标；系统拒绝恢复前台时输入返回 target_changed。
     * 已有窗口返回 ui_busy，不排队。务必 await，不可遗留选择 Promise。
     */
    choose(options: ChooseOptions): Promise<ChooseResult>;
  };
  desktop: {
    /** 本次原Explorer目标，最多32个完整文件系统路径；单条1024、总计8192 UTF-16，超量拒绝。空选区为[]；虚拟目录为null；虚拟选中项报错。不复制、不读剪贴板、不补当前目录。 */
    explorerContext(): Promise<ExplorerContextSnapshot>;
    /** 显式请求目录前置条件后的选区provider失败证据；仍抛错，不返回假空快照。
     * 新码selection_unavailable_after_directory由匹配Native证明；无隐式重试，成功形状不变。 */
    explorerContext(options: {selectionFailureStage:true}): Promise<ExplorerContextSnapshot>;
    /** 原目标单选区；成功确认无选区/空文本时为 {text:"",truncated:false}，provider/目标/读取失败仍报错。默认 reject，显式 truncate 按请求上限取 UTF-16 前缀；拆开代理对拒绝。
     * maxUtf16Units 为1–8192整数，默认128；仅请求上限+1，helper采集及动作结果64KiB界限不变。 */
    readSelectionText(options?: {overflow?: 'reject' | 'truncate'; maxUtf16Units?: number}): Promise<SelectionTextSnapshot>;
    getPointingRoot(): Promise<PointingRootObservation>;
    /** 只请求一次当前指向且身份匹配的根窗；原desktop目标保持不变。 */
    handoffPointingRoot(expected: PointingRootObservation, options: PointingRootHandoffOptions): Promise<PointingRootHandoffResult>;
    /** 显式CapturedTarget路径，原默认目标不变；每次复验租约/期限/身份及B前台。 */
    getWindowGeometryFor(target: CapturedTarget): Promise<WindowGeometry>;
    setWindowRectFor(target: CapturedTarget, rect: WindowRect, options: {frame:'outer'|'visible'}): Promise<{submitted:true;effectState:'unknown'}>;
    restoreWindowFor(target: CapturedTarget): Promise<{submitted:true}>;
    /** 显式B租约沿用身份/前台/取消/期限守卫；按提交时最大化状态切换，失败不重试。 */
    toggleMaximizeWindowFor(target: CapturedTarget): Promise<{submitted:true}>;
    trackWindowDragFor(target: CapturedTarget, options: WindowDragOptions): Promise<WindowDragStopped>;
    /** 显式PID与创建时间；1–5000ms；仅捕获该进程当前前台，不激活或枚举。 */
    captureForegroundTarget(options: CaptureForegroundOptions): Promise<CapturedTarget>;
    /** 原desktop目标不变；每次复核身份/前台/取消/期限；仅确认提交。 */
    sendShortcutTo(target: CapturedTarget, keys: number[], options?: {keyDownDelayMs?:number}): Promise<{submitted:true}>;
    sendTextTo(target: CapturedTarget, text: string): Promise<{submitted:true}>;
    /** 需当前App Hook和真实Service；只按下鼠标左键，沿用原desktop目标。结束/取消尝试收尾；失败可为unknown。 */
    pressLeftButton(): Promise<{submitted:true;effectState:'unknown'}>;
    /** 结束本调用拥有的按下；不激活/重选窗口，不确认物理设备状态。 */
    releaseLeftButton(): Promise<{ownedPressEnded:true;effectState:'unknown'}>;
    adjustVolume(options: VolumeAdjustOptions): Promise<VolumeAdjustResult>;
    /** 必填显式策略；逐项检查回执，无自动重试或补偿。 */
    stepBrightness(options: BrightnessStepOptions): Promise<BrightnessStepResult>;
    /** 本次提交时捕获的目标，不在调用时重新选择前台。进程名含 .exe。 */
    target(): Promise<{processName: string; windowRole: "unknown" | "application" | "desktop" | "taskbar"; title: string; processId: number; isForeground: boolean}>;
    /** CLI 可直接使用的原目标值快照；30 秒内提交，不重新选择前台。 */
    targetContext(): Promise<{window_handle: string; process_id: number; thread_id: number; process_created_file_time: string; expires_at_unix_ms: number}>;
    /** 明确 VK，修饰键在前；仅确认系统接纳输入，不确认业务动作完成。 */
    sendShortcut(keys: number[], options?: {keyDownDelayMs?: number; timing?: never} | {timing: ShortcutTiming; keyDownDelayMs?: never}): Promise<{submitted: true}>;
    /** 修饰键跨越整组普通键；延迟在修饰键就绪后、每个普通键按下后等待。 */
    sendKeySequence(modifiers: number[], keys: number[], options?: {keyDownDelayMs?: number}): Promise<{submitted: true}>;
    /** 只查固定隐藏常驻类，返回本ctx的一次性5秒身份快照；不读取依赖目录，不启动进程，不认证程序版本。 */
    captureRaiShotResult(options?:Readonly<{timeoutMs:number}>): Promise<RaiShotFileResult>;
    releaseRaiShotResult(requestId:string): Promise<RaiShotFileRelease>;
    findRaiShotResident(): Promise<RaiShotResident | null>;
    /** 复验身份后投递固定WM_APP+3；只确认入队，不确认截图；身份复验与PostMessage非原子，未知结果不重试。 */
    requestRaiShotRegion(resident:RaiShotResident): Promise<{queued:true;screenshotCompleted:false}>;
    /** 显式跨进程Unicode标准Edit适配；必选adapter，不猜控件或回退。最多8192 UTF-16单元，不含NUL。
     * 单条EM_REPLACESEL；仅确认消息处理，不确认正文接受；不与UIA读取原子绑定，超时/写后取消为unknown。 */
    win32EditReplaceSelection(text: string, options: {adapter:'native-edit'|'winforms-edit'}): Promise<{messageProcessed:true;effectState:'unknown'}>;
    /** Unicode 直接输入，不使用剪贴板。最多 65,536 个 UTF-16 单元，无 NUL。 */
    sendText(text: string): Promise<{submitted: true}>;
    /** 向原目标发送 Ctrl+C 并读取新文本。复制结果保留在剪贴板。 */
    copySelectionText(): Promise<string>;
    /** 向本次捕获且仍为前台的原目标发送一次左 Ctrl+C，不重抓目标或抢焦点。
     * 返回最终文本/文件列表快照；changed 只比较最终序号与复制前序号，不证明生产者。
     * 默认未变化抛 selection_unchanged；不恢复剪贴板，取消不撤销已发送输入。
     * 客户端最多等待 8 秒；不能保证取消立即抢占阻塞 Win32 调用。
     */
    copySelectionData(options?: SelectionCopyOptions): Promise<SelectionDataSnapshot>;
    /** 调用时只读采样物理坐标与当前按钮；不可区分未按下和不可用。 */
    getPointerState(): Promise<PointerState>;
    /** 现有worker内单次有界调用：20–2000ms，最多64次提交、201次主采样；10ms协作等待。
     * 不注入/消费输入、不还原窗口；非明确按下即停，返回停止原因而非拖拽完成。已提交不回滚。 */
    trackWindowDrag(options: WindowDragOptions): Promise<WindowDragStopped>;
    /** 原捕获窗口仍可见且为前台；DWM可见边界无可用值时报错，不回退外框。
     * windowDpi是GetDpiForWindow原值，不是坐标缩放因子；工作区为窗口所在或最近显示器。 */
    getWindowGeometry(): Promise<WindowGeometry>;
    /** 显式外框或可见边界；坐标i32，宽高1–65535，不裁剪工作区、不激活/改Z序、不隐式还原最大化窗口。
     * 一次异步SetWindowPos；仅确认提交，应用/DPI改变可调整结果；发起后的失败/取消/超时为unknown，无重试或补偿。 */
    setWindowRect(rect: WindowRect, options: {frame:'outer'|'visible'}): Promise<{submitted:true;effectState:'unknown'}>;
    /** 操作本次捕获且仍为前台的窗口；仅表示系统接纳请求，关闭可能弹出保存提示。
     * toggle_topmost按提交前原窗口状态切换置顶；不激活、移动或缩放窗口。
     * 沿用本次动作取消和期限；提交后的迟到或取消不撤销已提交操作。 */
    /** restore 显式请求原窗口正常显示，不激活、不切换最大化状态；submitted 不代表已还原。 */
    windowAction(operation: 'toggle_maximize' | 'restore' | 'toggle_topmost' | 'minimize' | 'close'): Promise<{submitted: true}>;
  };
  clipboard: {
    history: import('./clipboard-history-api').AsyncClipboardHistoryApi;
    /** 只读 Unicode 文本；没有文本格式时抛错。 */
    readText(): Promise<string>;
    /** 需要应用 native bridge；文本最多 65536 UTF-16 单元（可为空），无 NUL 或孤立代理项。
     * 文件最多 64 项，每项非空有效 Unicode、无 NUL，总计最多 65536 UTF-16 单元；[] 合法。
     * 路径不 trim、不验证绝对性/云盘/实际文件，也不查询或打开。
     * 无支持格式抛 unsupported_clipboard_format，不将图片/自定义格式当空文本。
     */
    readData(): Promise<ClipboardDataSnapshot>;
    /** 应用桥接写Unicode CF_HDROP；1–64项绝对Windows路径，总UTF-16不超65536。
     * 不查询或打开路径，不复制磁盘文件，不粘贴；替换全部剪贴板格式且不自动恢复。
     * 清空后的失败/取消为unknown；sequenceNumber仅为观察值，不证明独占或文件存在。 */
    writeFiles(paths: readonly string[]): Promise<{written:true;sequenceNumber:number}>;
    /** 替换全部格式，不自动恢复。excludeFromHistory 为临时回贴请求排除历史采集；仅遵守标记的采集器有效。 */
    writeText(text: string, options?: {excludeFromHistory?: boolean}): Promise<{written: true; sequenceNumber: number; writeId?: string}>;
  };
}

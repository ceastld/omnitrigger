# 通过内存回执检查注册范围，不访问真实用户注册表或连接配置。
. (Join-Path $PSScriptRoot '../crates/omnitrigger-app/src/browser_connector_install.ps1')
$script:root=Join-Path $PSScriptRoot 'mock-runtime'
$directory=Join-Path $script:root '0.1.0'
$script:state=@{cli_path=(Join-Path $directory 'omnitrigger-browser.exe');extension_id=$fixedExtensionId;registered=$true}
$pipe=Connector-Pipe
$other='a'*32
$script:hostData=@{
    name='com.omnitrigger.browser';type='stdio';path=(Join-Path $directory 'omnitrigger-browser-host.exe')
    allowed_origins=@("chrome-extension://$fixedExtensionId/")
}
$script:clientData=[pscustomobject]@{pipe=$pipe;extension_ids=@($fixedExtensionId)}
function Registered-Manifest {return (Join-Path $directory 'com.omnitrigger.browser.json')}
function Read-Json($Path,$Limit) {
    if ($Path.EndsWith('connection.json')) {return $script:clientData}
    return $script:hostData
}
function Invoke-Cli([string]$Arguments) {
    if ($Arguments -cnotmatch '^register --extension-id ([a-p,]+) --install-dir ') {throw '意外的注册命令'}
    $script:ids=$Matches[1] -split ','
    return (@{conflict=$null;registered=$true;extension_ids=$script:ids} | ConvertTo-Json)
}
if (-not (Test-OriginalRegistration $clientData $directory)) {throw '未识别旧的默认注册'}
$hostData.allowed_origins+="chrome-extension://$other/"
if (Test-OriginalRegistration $clientData $directory) {throw '不得迁移自定义来源'}
$hostData.allowed_origins=@("chrome-extension://$fixedExtensionId/")
Register-Connector $fixedExtensionId
if (($ids -join ',') -cne "$fixedExtensionId,$storeExtensionId") {throw '缺少解压版或商店版'}
$clientData.extension_ids=$ids
if (-not (Is-OurSharedConfig $clientData $pipe) -or (Test-OriginalRegistration $clientData $directory)) {throw '不得重复迁移'}
if (Is-OurSharedConfig $clientData 'other') {throw '不应接管其他管道'}
$clientData.extension_ids=@($fixedExtensionId,$other)
if (Is-OurSharedConfig $clientData $pipe) {throw '不应接管第三方配置'}
Register-Connector $other
if ($ids.Count -ne 1 -or $ids[0] -cne $other) {throw '不得扩展自定义注册的授权范围'}

[Setup]
AppId=OmniTrigger
AppName=OmniTrigger
AppVersion={#AppVersion}
VersionInfoVersion={#NumericVersion}
VersionInfoTextVersion={#AppVersion}
VersionInfoProductTextVersion={#ProductVersionText}
AppPublisher=OmniTrigger
AppPublisherURL=https://github.com/ceastld/omnitrigger
DefaultDirName={localappdata}\Programs\OmniTrigger
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
DisableDirPage=yes
DisableProgramGroupPage=yes
UsePreviousTasks=no
UninstallDisplayIcon={app}\omnitrigger.exe
SetupIconFile=..\crates\omnitrigger-app\assets\omnitrigger.ico
OutputBaseFilename=OmniTrigger-{#AppVersion}-windows-x86_64-setup
Compression=lzma2
SolidCompression=yes
WizardStyle=modern

[Tasks]
Name: "logintray"; Description: "登录 Windows 时在托盘启动 OmniTrigger"; Check: LoginShortcutExists
Name: "logintray"; Description: "登录 Windows 时在托盘启动 OmniTrigger"; Flags: unchecked; Check: not LoginShortcutExists

[Files]
Source: "{#Payload}\*"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs
Source: "compiler:license.txt"; DestDir: "{app}\licenses\inno-setup"

[Icons]
Name: "{userprograms}\OmniTrigger\OmniTrigger"; Filename: "{app}\omnitrigger.exe"
Name: "{userprograms}\OmniTrigger\OmniTrigger 测试"; Filename: "{app}\omnitrigger.exe"; Parameters: "--test-workspace"
Name: "{userstartup}\OmniTrigger 托盘"; Filename: "{app}\omnitrigger.exe"; Parameters: "--tray"; Tasks: logintray

[InstallDelete]
Type: files; Name: "{userstartup}\OmniTrigger 托盘.lnk"; Tasks: not logintray

[UninstallDelete]
Type: files; Name: "{userstartup}\OmniTrigger 托盘.lnk"

[Run]
Filename: "{app}\omnitrigger.exe"; Parameters: "--tray"; Flags: nowait runasoriginaluser; Check: StartInTray
Filename: "{app}\omnitrigger.exe"; Description: "启动 OmniTrigger"; Flags: postinstall nowait skipifsilent; Check: not StartInTray

[Code]
function LoginShortcutExists: Boolean;
begin
  Result := FileExists(ExpandConstant('{userstartup}\OmniTrigger 托盘.lnk'));
end;

function StartInTray: Boolean;
begin
  Result := ExpandConstant('{param:STARTINTRAY|0}') = '1';
end;

#include "uninstall-running.iss"

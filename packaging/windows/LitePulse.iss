; Keep the application ID stable across upgrades. The portable executable and
; installer use the same binary, version resource and per-user settings.
#define AppExe "LitePulse.exe"
#define AppVersion GetStringFileInfo(SourceExe, "ProductVersion")
#define FileVersion GetVersionNumbersString(SourceExe)

[Setup]
AppId={{2BED21A8-EA40-4B62-95F7-7755F9621D35}
AppName=LitePulse
AppVersion={#AppVersion}
AppPublisher=LitePulse
AppPublisherURL=https://github.com/ptsfdtz/LitePulse
AppUpdatesURL=https://github.com/ptsfdtz/LitePulse/releases/latest
VersionInfoVersion={#FileVersion}
VersionInfoProductVersion={#FileVersion}
VersionInfoProductTextVersion={#AppVersion}
VersionInfoDescription=LitePulse Setup
SetupArchitecture=x64
PrivilegesRequired=lowest
DefaultDirName={localappdata}\Programs\LitePulse
DisableProgramGroupPage=yes
DisableWelcomePage=no
UninstallDisplayIcon={app}\{#AppExe}
SetupIconFile=..\..\meter.ico
WizardStyle=modern
OutputBaseFilename=LitePulse-Setup-x64
Compression=lzma2
SolidCompression=yes
AppMutex=Local\LitePulse.Rust.GPUI.2
CloseApplications=no
RestartApplications=no
ShowLanguageDialog=no

[Languages]
Name: "en"; MessagesFile: "compiler:Default.isl"
Name: "zh"; MessagesFile: "compiler:Languages\ChineseSimplified.isl"

[CustomMessages]
en.NewerInstalled=A newer version of LitePulse is already installed in this folder.
zh.NewerInstalled=此目录已安装更新版本的 LitePulse。
en.LaunchSensors=Open LitePulse sensors (Windows will request administrator permission)
zh.LaunchSensors=启动 LitePulse 并查看传感器（Windows 将请求管理员授权）

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked

[Files]
Source: "{#SourceExe}"; DestDir: "{app}"; DestName: "{#AppExe}"; Flags: replacesameversion

[Icons]
Name: "{userprograms}\LitePulse"; Filename: "{app}\{#AppExe}"; WorkingDir: "{app}"
Name: "{userdesktop}\LitePulse"; Filename: "{app}\{#AppExe}"; WorkingDir: "{app}"; Tasks: desktopicon

[Run]
Filename: "{app}\{#AppExe}"; Parameters: "--sensors"; Description: "{cm:LaunchSensors}"; Flags: nowait postinstall skipifsilent

[Code]
function PrepareToInstall(var NeedsRestart: Boolean): String;
var
  Installed, Incoming: Int64;
begin
  Result := '';
  if GetPackedVersion(ExpandConstant('{app}\{#AppExe}'), Installed) and
     StrToVersion('{#FileVersion}', Incoming) and
     (ComparePackedVersion(Installed, Incoming) > 0) then
    Result := CustomMessage('NewerInstalled');
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
var
  Key, Command: String;
begin
  if CurUninstallStep = usPostUninstall then begin
    Key := 'Software\Microsoft\Windows\CurrentVersion\Run';
    if RegQueryStringValue(HKCU, Key, 'LitePulse', Command) and
       (CompareText(Command, ExpandConstant('"{app}\{#AppExe}" --startup')) = 0) then
      RegDeleteValue(HKCU, Key, 'LitePulse');
  end;
end;

; Alice per-user Windows installer (Inno Setup 6).
; Installs the native app, the audit/self-check CLI, the icon and documents
; under %LOCALAPPDATA%\Alice\App. No administrator rights are needed.
; The same folder and exe name keep auto-update compatible with every 1.x build.

#define MyAppName "Alice"
#ifndef MyAppVersion
#define MyAppVersion "1.7.8"
#endif
#define MyAppPublisher "fuvji"
#define MyAppExeName "Alice.exe"
#define MyAppURL "https://fuvji.github.io/alice/"

[Setup]
AppId={{B6F7D5E2-2E1A-4C5B-9A6A-3D9C4F2A7E11}
AppName={#MyAppName}
AppVersion={#MyAppVersion}
AppVerName={#MyAppName} {#MyAppVersion}
AppPublisher={#MyAppPublisher}
AppPublisherURL={#MyAppURL}
AppSupportURL={#MyAppURL}
AppUpdatesURL={#MyAppURL}
AppComments=Fast, quiet, private browser
DefaultDirName={localappdata}\Alice\App
DefaultGroupName=Alice
DisableProgramGroupPage=yes
DisableWelcomePage=no
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
OutputDir=..\dist
OutputBaseFilename=Alice-Setup
SetupIconFile=..\runtime\alice.ico
UninstallDisplayIcon={app}\Alice.exe
UninstallDisplayName={#MyAppName}
CloseApplications=yes
RestartApplications=no
Compression=lzma2/max
SolidCompression=yes
WizardStyle=modern
VersionInfoVersion={#MyAppVersion}.0
VersionInfoProductName=Alice
VersionInfoCompany=fuvji
VersionInfoDescription=Alice - fast, quiet, private

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "desktopicon"; Description: "Create a Desktop shortcut"; GroupDescription: "Shortcuts:"

[InstallDelete]
; Remove shortcuts from older Alice and Alice Browser builds before the new ones are made.
Type: files; Name: "{autoprograms}\Alice\Alice.lnk"
Type: files; Name: "{autoprograms}\Alice\Alice Browser.lnk"
Type: files; Name: "{autoprograms}\Alice\Uninstall Alice Browser.lnk"
Type: dirifempty; Name: "{autoprograms}\Alice"
Type: files; Name: "{autoprograms}\Alice Browser\Alice Browser.lnk"
Type: files; Name: "{autoprograms}\Alice Browser\Uninstall Alice Browser.lnk"
Type: dirifempty; Name: "{autoprograms}\Alice Browser"
Type: files; Name: "{userdesktop}\Alice.lnk"
Type: files; Name: "{userdesktop}\Alice Browser.lnk"

[Files]
Source: "..\target\release\alice-app.exe"; DestDir: "{app}"; DestName: "Alice.exe"; Flags: ignoreversion
; Full uninstaller: stops Alice, runs unins000.exe silently and removes every
; folder, shortcut and registry key (the in-app uninstall and the Start Menu
; "Uninstall Alice" shortcut launch it).
Source: "..\target\release\alice-uninstall.exe"; DestDir: "{app}"; DestName: "Uninstall Alice.exe"; Flags: ignoreversion
Source: "..\target\release\alice.exe"; DestDir: "{app}"; DestName: "alice-cli.exe"; Flags: ignoreversion
Source: "..\runtime\alice.ico"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\LICENSE"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\README.md"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
; Shortcuts read the icon embedded in Alice.exe, so Start, search, Explorer
; and the uninstaller all show the same icon without depending on the loose
; alice.ico file (still installed for older builds and manual use).
Name: "{group}\Alice"; Filename: "{app}\Alice.exe"; IconFilename: "{app}\Alice.exe"; Comment: "Alice - fast, quiet, private"
Name: "{group}\Uninstall Alice"; Filename: "{app}\Uninstall Alice.exe"; IconFilename: "{app}\Alice.exe"; Comment: "Remove Alice and its profile data"
Name: "{userdesktop}\Alice"; Filename: "{app}\Alice.exe"; IconFilename: "{app}\Alice.exe"; Comment: "Alice - fast, quiet, private"; Tasks: desktopicon

[Registry]
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\App Paths\Alice.exe"; ValueType: string; ValueName: ""; ValueData: "{app}\Alice.exe"; Flags: uninsdeletekey
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\App Paths\Alice.exe"; ValueType: string; ValueName: "Path"; ValueData: "{app}"
; Default browser candidate: StartMenuInternet client, URL/file associations and RegisteredApplications.
Root: HKCU; Subkey: "Software\Clients\StartMenuInternet\Alice"; ValueType: string; ValueName: ""; ValueData: "Alice"; Flags: uninsdeletekey
Root: HKCU; Subkey: "Software\Clients\StartMenuInternet\Alice\DefaultIcon"; ValueType: string; ValueName: ""; ValueData: "{app}\Alice.exe,0"
Root: HKCU; Subkey: "Software\Clients\StartMenuInternet\Alice\shell\open\command"; ValueType: string; ValueName: ""; ValueData: """{app}\Alice.exe"""
Root: HKCU; Subkey: "Software\Clients\StartMenuInternet\Alice\Capabilities"; ValueType: string; ValueName: "ApplicationName"; ValueData: "Alice"
Root: HKCU; Subkey: "Software\Clients\StartMenuInternet\Alice\Capabilities"; ValueType: string; ValueName: "ApplicationDescription"; ValueData: "Alice - fast, quiet, private"
Root: HKCU; Subkey: "Software\Clients\StartMenuInternet\Alice\Capabilities"; ValueType: string; ValueName: "ApplicationIcon"; ValueData: "{app}\Alice.exe,0"
Root: HKCU; Subkey: "Software\Clients\StartMenuInternet\Alice\Capabilities\URLAssociations"; ValueType: string; ValueName: "http"; ValueData: "AliceHTML"
Root: HKCU; Subkey: "Software\Clients\StartMenuInternet\Alice\Capabilities\URLAssociations"; ValueType: string; ValueName: "https"; ValueData: "AliceHTML"
Root: HKCU; Subkey: "Software\Clients\StartMenuInternet\Alice\Capabilities\FileAssociations"; ValueType: string; ValueName: ".htm"; ValueData: "AliceHTML"
Root: HKCU; Subkey: "Software\Clients\StartMenuInternet\Alice\Capabilities\FileAssociations"; ValueType: string; ValueName: ".html"; ValueData: "AliceHTML"
Root: HKCU; Subkey: "Software\Clients\StartMenuInternet\Alice\Capabilities\FileAssociations"; ValueType: string; ValueName: ".shtml"; ValueData: "AliceHTML"
Root: HKCU; Subkey: "Software\Clients\StartMenuInternet\Alice\Capabilities\FileAssociations"; ValueType: string; ValueName: ".xht"; ValueData: "AliceHTML"
Root: HKCU; Subkey: "Software\Clients\StartMenuInternet\Alice\Capabilities\FileAssociations"; ValueType: string; ValueName: ".xhtml"; ValueData: "AliceHTML"
Root: HKCU; Subkey: "Software\RegisteredApplications"; ValueType: string; ValueName: "Alice"; ValueData: "Software\Clients\StartMenuInternet\Alice\Capabilities"; Flags: uninsdeletevalue
Root: HKCU; Subkey: "Software\Classes\AliceHTML"; ValueType: string; ValueName: ""; ValueData: "Alice HTML Document"; Flags: uninsdeletekey
Root: HKCU; Subkey: "Software\Classes\AliceHTML\DefaultIcon"; ValueType: string; ValueName: ""; ValueData: "{app}\Alice.exe,0"
Root: HKCU; Subkey: "Software\Classes\AliceHTML\Application"; ValueType: string; ValueName: "ApplicationName"; ValueData: "Alice"
Root: HKCU; Subkey: "Software\Classes\AliceHTML\Application"; ValueType: string; ValueName: "ApplicationIcon"; ValueData: "{app}\Alice.exe,0"
Root: HKCU; Subkey: "Software\Classes\AliceHTML\shell\open\command"; ValueType: string; ValueName: ""; ValueData: """{app}\Alice.exe"" ""%1"""

[Run]
Filename: "{app}\Alice.exe"; Description: "Launch Alice"; Flags: nowait postinstall skipifsilent

[UninstallDelete]
; Uninstall removes every Alice file: profile, favicon cache, update helper
; files, settings, bookmarks, logs and the legacy folders of older builds.
; The [Code] step below deletes the whole {localappdata}\Alice folder and the
; per-user registry entries as well, so nothing is left behind.
Type: filesandordirs; Name: "{localappdata}\Alice\WebView2"
Type: filesandordirs; Name: "{localappdata}\Alice\update"
Type: filesandordirs; Name: "{localappdata}\Alice\icons"
Type: files; Name: "{localappdata}\Alice\settings.conf"
Type: files; Name: "{localappdata}\Alice\bookmarks.tsv"
Type: files; Name: "{localappdata}\Alice\app.log"
Type: files; Name: "{localappdata}\Alice\update-check.txt"
Type: files; Name: "{autoprograms}\Alice\Alice.lnk"
Type: files; Name: "{autoprograms}\Alice\Uninstall Alice.lnk"
Type: dirifempty; Name: "{autoprograms}\Alice"
Type: files; Name: "{autoprograms}\Alice Browser\Alice Browser.lnk"
Type: files; Name: "{autoprograms}\Alice Browser\Uninstall Alice Browser.lnk"
Type: dirifempty; Name: "{autoprograms}\Alice Browser"
Type: files; Name: "{userdesktop}\Alice.lnk"
Type: files; Name: "{userdesktop}\Alice Browser.lnk"

[Code]
// Before the first run, make sure the WebView2 Runtime is present. Alice
// installs per-user (PrivilegesRequired=lowest), so the official Evergreen
// bootstrapper also installs per-user with no administrator rights. Nothing is
// bundled in the setup; the bootstrapper is downloaded only when missing and
// deleted right after it runs.
const
  WebView2BootstrapperUrl = 'https://go.microsoft.com/fwlink/p/?LinkId=2124703';

function WebView2VersionPresent(const Version: String): Boolean;
var
  Value: String;
  I, Parts, PartLen: Integer;
  NonZero: Boolean;
begin
  Value := Trim(Version);
  Result := False;
  if Value = '' then Exit;
  Parts := 1;
  PartLen := 0;
  NonZero := False;
  for I := 1 to Length(Value) do
  begin
    if Value[I] = '.' then
    begin
      if PartLen = 0 then Exit;
      Inc(Parts);
      PartLen := 0;
      if Parts > 4 then Exit;
    end
    else if (Value[I] >= '0') and (Value[I] <= '9') then
    begin
      Inc(PartLen);
      if PartLen > 6 then Exit;
      if Value[I] <> '0' then NonZero := True;
    end
    else
      Exit;
  end;
  Result := (PartLen > 0) and NonZero;
end;

function WebView2Installed: Boolean;
var
  Key: String;
  Pv: String;
begin
  Key := 'Software\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}';
  Result := False;
  if RegQueryStringValue(HKCU, Key, 'pv', Pv) then
    if WebView2VersionPresent(Pv) then
    begin
      Result := True;
      Exit;
    end;
  if RegQueryStringValue(HKLM32, Key, 'pv', Pv) then
    if WebView2VersionPresent(Pv) then
    begin
      Result := True;
      Exit;
    end;
  if RegQueryStringValue(HKLM64, Key, 'pv', Pv) then
    if WebView2VersionPresent(Pv) then
      Result := True;
end;

function EnsureWebView2: String;
var
  Bootstrapper: String;
  Downloaded: Boolean;
  ResultCode: Integer;
  Attempts: Integer;
begin
  Result := '';
  Attempts := 0;
  while not WebView2Installed do
  begin
    Inc(Attempts);
    Bootstrapper := ExpandConstant('{tmp}\MicrosoftEdgeWebview2Setup.exe');
    DeleteFile(Bootstrapper);
    Downloaded := False;
    try
      DownloadTemporaryFile(WebView2BootstrapperUrl, 'MicrosoftEdgeWebview2Setup.exe', '', nil);
      Downloaded := True;
    except
      Downloaded := False;
    end;
    if not Downloaded then
    begin
      if WizardSilent then
      begin
        if Attempts >= 2 then
        begin
          Result := 'Alice needs WebView2, which could not be downloaded. Connect to the internet and run the installer again.';
          Exit;
        end;
      end
      else if MsgBox('Could not download WebView2. Check the internet connection.', mbError, MB_RETRYCANCEL) <> IDRETRY then
      begin
        Result := 'Alice needs WebView2, which could not be downloaded. Connect to the internet and run the installer again.';
        Exit;
      end;
      Continue;
    end;
    ResultCode := -1;
    if not Exec(Bootstrapper, '/silent /install', '', SW_HIDE, ewWaitUntilTerminated, ResultCode) then
      ResultCode := -1;
    DeleteFile(Bootstrapper);
    if WebView2Installed then
      Exit;
    if WizardSilent then
    begin
      if Attempts >= 2 then
      begin
        Result := Format('Alice could not install WebView2 (code %d). Connect to the internet and run the installer again.', [ResultCode]);
        Exit;
      end;
    end
    else if MsgBox(Format('WebView2 setup failed (code %d).', [ResultCode]), mbError, MB_RETRYCANCEL) <> IDRETRY then
    begin
      Result := Format('Alice could not install WebView2 (code %d). Connect to the internet and run the installer again.', [ResultCode]);
      Exit;
    end;
  end;
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
begin
  Result := EnsureWebView2;
end;

// Uninstall leaves nothing: remove the whole per-user Alice data folder
// (profile, favicon cache, update files, settings, bookmarks, logs and any
// other file Alice wrote) and every per-user registry entry Alice can create.
// The folder delete retries briefly because the browser process may still be
// closing when the uninstaller runs.
procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
var
  DataDir: String;
  Attempt: Integer;
begin
  if CurUninstallStep = usPostUninstall then
  begin
    DataDir := ExpandConstant('{localappdata}\Alice');
    for Attempt := 1 to 20 do
    begin
      DelTree(DataDir, True, True, True);
      if not DirExists(DataDir) then
        Break;
      Sleep(250);
    end;
    RegDeleteKeyIncludingSubkeys(HKCU, 'Software\Clients\StartMenuInternet\Alice');
    RegDeleteKeyIncludingSubkeys(HKCU, 'Software\Classes\AliceHTML');
    RegDeleteKeyIncludingSubkeys(HKCU, 'Software\Microsoft\Windows\CurrentVersion\App Paths\Alice.exe');
    RegDeleteValue(HKCU, 'Software\RegisteredApplications', 'Alice');
  end;
end;

; Alice Browser per-user Windows installer (Inno Setup 6).
; Installs the native app, the audit/self-check CLI, the icon and documents
; under %LOCALAPPDATA%\Alice\App. No administrator rights are needed.
; The same folder and exe name keep auto-update compatible with every 1.x build.

#define MyAppName "Alice Browser"
#ifndef MyAppVersion
#define MyAppVersion "1.2.0"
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
DefaultGroupName=Alice Browser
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
VersionInfoProductName=Alice Browser
VersionInfoCompany=fuvji
VersionInfoDescription=Alice Browser - fast, quiet, private

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "desktopicon"; Description: "Create a Desktop shortcut"; GroupDescription: "Shortcuts:"; Flags: checkedonce

[InstallDelete]
; Remove shortcuts from older "Alice" builds before the renamed ones are made.
Type: files; Name: "{autoprograms}\Alice\Alice.lnk"
Type: dirifempty; Name: "{autoprograms}\Alice"
Type: files; Name: "{userdesktop}\Alice.lnk"

[Files]
Source: "..\target\release\alice-app.exe"; DestDir: "{app}"; DestName: "Alice.exe"; Flags: ignoreversion
Source: "..\target\release\alice.exe"; DestDir: "{app}"; DestName: "alice-cli.exe"; Flags: ignoreversion
Source: "..\runtime\alice.ico"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\LICENSE"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\README.md"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{group}\Alice Browser"; Filename: "{app}\Alice.exe"; IconFilename: "{app}\alice.ico"; Comment: "Alice Browser - fast, quiet, private"
Name: "{group}\Uninstall Alice Browser"; Filename: "{uninstallexe}"; IconFilename: "{app}\alice.ico"; Comment: "Remove Alice Browser and its profile data"
Name: "{userdesktop}\Alice Browser"; Filename: "{app}\Alice.exe"; IconFilename: "{app}\alice.ico"; Comment: "Alice Browser - fast, quiet, private"; Tasks: desktopicon

[Registry]
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\App Paths\Alice.exe"; ValueType: string; ValueName: ""; ValueData: "{app}\Alice.exe"; Flags: uninsdeletekey
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\App Paths\Alice.exe"; ValueType: string; ValueName: "Path"; ValueData: "{app}"
; Default browser candidate: StartMenuInternet client, URL/file associations and RegisteredApplications.
Root: HKCU; Subkey: "Software\Clients\StartMenuInternet\Alice"; ValueType: string; ValueName: ""; ValueData: "Alice Browser"; Flags: uninsdeletekey
Root: HKCU; Subkey: "Software\Clients\StartMenuInternet\Alice\DefaultIcon"; ValueType: string; ValueName: ""; ValueData: "{app}\Alice.exe,0"
Root: HKCU; Subkey: "Software\Clients\StartMenuInternet\Alice\shell\open\command"; ValueType: string; ValueName: ""; ValueData: """{app}\Alice.exe"""
Root: HKCU; Subkey: "Software\Clients\StartMenuInternet\Alice\Capabilities"; ValueType: string; ValueName: "ApplicationName"; ValueData: "Alice Browser"
Root: HKCU; Subkey: "Software\Clients\StartMenuInternet\Alice\Capabilities"; ValueType: string; ValueName: "ApplicationDescription"; ValueData: "Alice Browser - fast, quiet, private"
Root: HKCU; Subkey: "Software\Clients\StartMenuInternet\Alice\Capabilities"; ValueType: string; ValueName: "ApplicationIcon"; ValueData: "{app}\Alice.exe,0"
Root: HKCU; Subkey: "Software\Clients\StartMenuInternet\Alice\Capabilities\URLAssociations"; ValueType: string; ValueName: "http"; ValueData: "AliceHTML"
Root: HKCU; Subkey: "Software\Clients\StartMenuInternet\Alice\Capabilities\URLAssociations"; ValueType: string; ValueName: "https"; ValueData: "AliceHTML"
Root: HKCU; Subkey: "Software\Clients\StartMenuInternet\Alice\Capabilities\FileAssociations"; ValueType: string; ValueName: ".htm"; ValueData: "AliceHTML"
Root: HKCU; Subkey: "Software\Clients\StartMenuInternet\Alice\Capabilities\FileAssociations"; ValueType: string; ValueName: ".html"; ValueData: "AliceHTML"
Root: HKCU; Subkey: "Software\Clients\StartMenuInternet\Alice\Capabilities\FileAssociations"; ValueType: string; ValueName: ".shtml"; ValueData: "AliceHTML"
Root: HKCU; Subkey: "Software\Clients\StartMenuInternet\Alice\Capabilities\FileAssociations"; ValueType: string; ValueName: ".xht"; ValueData: "AliceHTML"
Root: HKCU; Subkey: "Software\Clients\StartMenuInternet\Alice\Capabilities\FileAssociations"; ValueType: string; ValueName: ".xhtml"; ValueData: "AliceHTML"
Root: HKCU; Subkey: "Software\RegisteredApplications"; ValueType: string; ValueName: "Alice"; ValueData: "Software\Clients\StartMenuInternet\Alice\Capabilities"; Flags: uninsdeletevalue
Root: HKCU; Subkey: "Software\Classes\AliceHTML"; ValueType: string; ValueName: ""; ValueData: "Alice Browser HTML Document"; Flags: uninsdeletekey
Root: HKCU; Subkey: "Software\Classes\AliceHTML\DefaultIcon"; ValueType: string; ValueName: ""; ValueData: "{app}\Alice.exe,0"
Root: HKCU; Subkey: "Software\Classes\AliceHTML\Application"; ValueType: string; ValueName: "ApplicationName"; ValueData: "Alice Browser"
Root: HKCU; Subkey: "Software\Classes\AliceHTML\Application"; ValueType: string; ValueName: "ApplicationIcon"; ValueData: "{app}\Alice.exe,0"
Root: HKCU; Subkey: "Software\Classes\AliceHTML\shell\open\command"; ValueType: string; ValueName: ""; ValueData: """{app}\Alice.exe"" ""%1"""

[Run]
Filename: "{app}\Alice.exe"; Description: "Launch Alice Browser"; Flags: nowait postinstall skipifsilent

[UninstallDelete]
; Uninstall removes the profile, favicon cache, update helper files and app data.
Type: filesandordirs; Name: "{localappdata}\Alice\WebView2"
Type: filesandordirs; Name: "{localappdata}\Alice\update"
Type: filesandordirs; Name: "{localappdata}\Alice\icons"
Type: files; Name: "{localappdata}\Alice\settings.conf"
Type: files; Name: "{localappdata}\Alice\bookmarks.tsv"
Type: files; Name: "{localappdata}\Alice\history.tsv"
Type: files; Name: "{localappdata}\Alice\app.log"
Type: dirifempty; Name: "{localappdata}\Alice"
Type: files; Name: "{autoprograms}\Alice\Alice.lnk"
Type: dirifempty; Name: "{autoprograms}\Alice"

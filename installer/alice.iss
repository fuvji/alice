; Alice per-user Windows installer (Inno Setup 6).
; Installs the native app, the audit/self-check CLI, the icon and documents
; under %LOCALAPPDATA%\Alice\App. No administrator rights are needed.

#define MyAppName "Alice"
#ifndef MyAppVersion
#define MyAppVersion "1.1.6"
#endif
#define MyAppPublisher "fuvji"
#define MyAppExeName "Alice.exe"

[Setup]
AppId={{B6F7D5E2-2E1A-4C5B-9A6A-3D9C4F2A7E11}
AppName={#MyAppName}
AppVersion={#MyAppVersion}
AppVerName={#MyAppName} {#MyAppVersion}
AppPublisher={#MyAppPublisher}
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
Compression=lzma2/max
SolidCompression=yes
WizardStyle=modern
VersionInfoVersion={#MyAppVersion}.0
VersionInfoProductName=Alice
VersionInfoDescription=Alice - the quiet browser

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "desktopicon"; Description: "Create a Desktop shortcut"; GroupDescription: "Shortcuts:"; Flags: checkedonce

[Files]
Source: "..\target\release\alice-app.exe"; DestDir: "{app}"; DestName: "Alice.exe"; Flags: ignoreversion
Source: "..\target\release\alice.exe"; DestDir: "{app}"; DestName: "alice-cli.exe"; Flags: ignoreversion
Source: "..\runtime\alice.ico"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\LICENSE"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\README.md"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{group}\Alice"; Filename: "{app}\Alice.exe"; IconFilename: "{app}\alice.ico"; Comment: "Alice - the quiet browser"
Name: "{userdesktop}\Alice"; Filename: "{app}\Alice.exe"; IconFilename: "{app}\alice.ico"; Comment: "Alice - the quiet browser"; Tasks: desktopicon

[Registry]
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\App Paths\Alice.exe"; ValueType: string; ValueName: ""; ValueData: "{app}\Alice.exe"; Flags: uninsdeletekey
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\App Paths\Alice.exe"; ValueType: string; ValueName: "Path"; ValueData: "{app}"
; Default browser candidate: StartMenuInternet client, URL/file associations and RegisteredApplications.
Root: HKCU; Subkey: "Software\Clients\StartMenuInternet\Alice"; ValueType: string; ValueName: ""; ValueData: "Alice"; Flags: uninsdeletekey
Root: HKCU; Subkey: "Software\Clients\StartMenuInternet\Alice\DefaultIcon"; ValueType: string; ValueName: ""; ValueData: "{app}\Alice.exe,0"
Root: HKCU; Subkey: "Software\Clients\StartMenuInternet\Alice\shell\open\command"; ValueType: string; ValueName: ""; ValueData: """{app}\Alice.exe"""
Root: HKCU; Subkey: "Software\Clients\StartMenuInternet\Alice\Capabilities"; ValueType: string; ValueName: "ApplicationName"; ValueData: "Alice"
Root: HKCU; Subkey: "Software\Clients\StartMenuInternet\Alice\Capabilities"; ValueType: string; ValueName: "ApplicationDescription"; ValueData: "Alice - the quiet browser"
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
Type: filesandordirs; Name: "{localappdata}\Alice\WebView2"

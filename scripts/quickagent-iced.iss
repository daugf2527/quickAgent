; QuickAgent Desktop (desktop-iced) Windows x64 Installer Script for Inno Setup 6
; Invoked by scripts\package-windows-iced.ps1

#ifndef AppVersion
  #define AppVersion "0.2.1"
#endif
#ifndef StageDir
  #define StageDir "..\dist\windows-stage"
#endif
#ifndef OutputDir
  #define OutputDir "..\dist"
#endif
#ifndef IconFile
  #define IconFile "..\desktop-iced\assets\icons\icon.ico"
#endif

[Setup]
AppId={{7B4E2D91-8A4C-4F18-B9C2-3D5A6E8F1024}
AppName=QuickAgent
AppVersion={#AppVersion}
AppPublisher=QuickAgent
DefaultDirName={autopf}\QuickAgent
DefaultGroupName=QuickAgent
AllowNoIcons=yes
PrivilegesRequired=lowest
PrivilegesRequiredOverridesAllowed=dialog
OutputDir={#OutputDir}
OutputBaseFilename=QuickAgent-Setup-{#AppVersion}-x64
SetupIconFile={#IconFile}
UninstallDisplayIcon={app}\quickagent-iced.exe
Compression=lzma2/max
SolidCompression=yes
WizardStyle=modern
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
CloseApplications=yes
RestartApplications=no

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "desktopicon"; Description: "Create a desktop shortcut (&D)"; GroupDescription: "Additional shortcuts:"; Flags: checkedonce

[Files]
Source: "{#StageDir}\*"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs createallsubdirs

[Icons]
Name: "{group}\QuickAgent"; Filename: "{app}\quickagent-iced.exe"; WorkingDir: "{app}"
Name: "{group}\Uninstall QuickAgent"; Filename: "{uninstallexe}"
Name: "{autodesktop}\QuickAgent"; Filename: "{app}\quickagent-iced.exe"; WorkingDir: "{app}"; Tasks: desktopicon

[Run]
Filename: "{app}\quickagent-iced.exe"; Description: "Launch QuickAgent now"; Flags: nowait postinstall skipifsilent

; Graft's Windows installer (Inno Setup 6). .github/workflows/release.yml runs it:
;
;   iscc /DVersion=0.1.0 /DStage=C:\full\path\to\stage packaging\windows\graft.iss
;
; Stage holds graft.exe, LICENSE and licences\ (and the zip's README.txt, left out here).
; It installs for the current user only, so Windows doesn't ask for an administrator.

#ifndef Version
  #error Give the version: /DVersion=0.1.0
#endif
#ifndef Stage
  #error Give the folder with graft.exe: /DStage=...
#endif

[Setup]
; Never change AppId: it is how a new version finds the one to replace.
AppId={{8276A6A4-CF85-4CEA-ACE4-C3DEF478CDAF}
AppName=Graft
AppVersion={#Version}
AppVerName=Graft {#Version}
AppPublisher=Andrei Golubev
AppPublisherURL=https://github.com/golubevcg/graft
AppSupportURL=https://golubevcg.github.io/graft/
AppUpdatesURL=https://github.com/golubevcg/graft/releases
VersionInfoVersion={#Version}
DefaultDirName={autopf}\Graft
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0
; One page (a desktop shortcut or not), then it installs.
DisableDirPage=yes
DisableProgramGroupPage=yes
DisableReadyPage=yes
WizardStyle=modern
SetupIconFile=..\..\assets\icon\graft.ico
UninstallDisplayIcon={app}\graft.exe
UninstallDisplayName=Graft
Compression=lzma2/max
SolidCompression=yes
OutputDir=.
OutputBaseFilename=Graft-Windows-setup

[Tasks]
Name: "desktopicon"; Description: "Put a shortcut on the &desktop"; Flags: unchecked

[Files]
Source: "{#Stage}\*"; Excludes: "README.txt"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs

[Icons]
Name: "{autoprograms}\Graft"; Filename: "{app}\graft.exe"
Name: "{autodesktop}\Graft"; Filename: "{app}\graft.exe"; Tasks: desktopicon

[Run]
Filename: "{app}\graft.exe"; Description: "Start Graft"; Flags: nowait postinstall skipifsilent

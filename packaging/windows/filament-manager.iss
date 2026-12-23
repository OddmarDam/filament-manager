; Windows installer (Inno Setup 6). CI builds it:
;   iscc /DAppVersion=0.2.5 /DTag=v0.2.5 /DSourceDir=<folder with filament-manager.exe> packaging\windows\filament-manager.iss
; It installs for the current user only (no admin prompt), in %LOCALAPPDATA%\Programs, so the app
; can still update itself; the updater then writes the new version into the "Installed apps" entry
; (see UNINSTALL_KEY in src/updater.rs, which must match AppId below).

#ifndef AppVersion
  #define AppVersion "0.0.0"
#endif
#ifndef Tag
  #define Tag "v" + AppVersion
#endif
#ifndef SourceDir
  #define SourceDir "..\..\target\release"
#endif

[Setup]
AppId={{1f7fc273-262c-412b-94ca-3ed53628bcc0}
AppName=Filament Manager
AppVersion={#AppVersion}
AppVerName=Filament Manager {#AppVersion}
AppPublisher=Oddmar Dam
AppPublisherURL=https://github.com/OddmarDam/filament-manager
AppSupportURL=https://github.com/OddmarDam/filament-manager/issues
AppUpdatesURL=https://github.com/OddmarDam/filament-manager/releases
VersionInfoVersion={#AppVersion}
DefaultDirName={localappdata}\Programs\Filament Manager
DisableProgramGroupPage=yes
DisableDirPage=auto
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
OutputDir=..\..\dist
OutputBaseFilename=filament-manager-{#Tag}-windows-x86_64-setup
SetupIconFile=..\..\assets\filament-manager.ico
UninstallDisplayIcon={app}\filament-manager.ico
UninstallDisplayName=Filament Manager
WizardStyle=modern
Compression=lzma2
SolidCompression=yes
CloseApplications=yes

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked

[Files]
Source: "{#SourceDir}\filament-manager.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\assets\*"; DestDir: "{app}\assets"; Flags: ignoreversion recursesubdirs
Source: "..\..\assets\filament-manager.ico"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\README.md"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\LICENSE-MIT"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\LICENSE-APACHE"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\assets\fonts\Inter-LICENSE.txt"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\Filament Manager"; Filename: "{app}\filament-manager.exe"; IconFilename: "{app}\filament-manager.ico"
Name: "{autodesktop}\Filament Manager"; Filename: "{app}\filament-manager.exe"; IconFilename: "{app}\filament-manager.ico"; Tasks: desktopicon

[Run]
Filename: "{app}\filament-manager.exe"; Description: "{cm:LaunchProgram,Filament Manager}"; Flags: nowait postinstall skipifsilent

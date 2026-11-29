; Installer for a staged package. build/package.ps1 passes Version, Stage (the
; staged folder), OutDir, OutName and Threads.
;
; Installs per user: niinii writes niinii.toml next to itself, and Postgres
; writes its cluster and logs under data/, so the folder must be writable
; without elevation.

[Setup]
; Identifies the installation for upgrades and uninstalling; never change it.
AppId={{811B71C5-6A18-4DFF-84F6-7DFA7B95AD4B}
AppName=niinii
AppVersion={#Version}
AppPublisher=Netdex
AppPublisherURL=https://github.com/Netdex/niinii
PrivilegesRequired=lowest
DefaultDirName={autopf}\niinii
DisableProgramGroupPage=yes
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
OutputDir={#OutDir}
OutputBaseFilename={#OutName}
SetupIconFile=..\niinii\res\niinii.ico
UninstallDisplayIcon={app}\niinii.exe
WizardStyle=modern
Compression=lzma2/normal
SolidCompression=yes
LZMAUseSeparateProcess=yes
LZMANumBlockThreads={#Threads}

[InstallDelete]
; Nothing of an older ichiran build may remain.
Type: filesandordirs; Name: "{app}\data"

[Files]
Source: "{#Stage}\*"; DestDir: "{app}"; Flags: recursesubdirs createallsubdirs ignoreversion

[Icons]
Name: "{autoprograms}\niinii"; Filename: "{app}\niinii.exe"; WorkingDir: "{app}"

[Run]
Filename: "{app}\niinii.exe"; WorkingDir: "{app}"; Description: "Launch niinii"; Flags: nowait postinstall skipifsilent

[UninstallDelete]
; Postgres writes to the cluster and its logs at run time. Settings
; (niinii.toml) and the window layout (imgui.ini) are kept.
Type: filesandordirs; Name: "{app}\data"

#ifndef AppVersion
  #define AppVersion "2.0.1"
#endif
#ifndef ReleaseTag
  #define ReleaseTag "v2.0.1"
#endif
#ifndef RepoRoot
  #define RepoRoot ".."
#endif
#ifndef SourceExe
  #define SourceExe RepoRoot + "\target\release\prep.exe"
#endif
#ifndef OutputDirPath
  #define OutputDirPath RepoRoot + "\dist"
#endif

[Setup]
AppId={{7B6C3D52-8B1E-4D1F-A428-9E2E5F30A618}
AppName=PREP
AppVersion={#AppVersion}
AppVerName=PREP {#ReleaseTag}
AppPublisher=mlabsnz2022
AppPublisherURL=https://mlabsnz2022.github.io/prep/
AppSupportURL=https://github.com/mlabsnz2022/prep/issues
AppUpdatesURL=https://github.com/mlabsnz2022/prep/releases
DefaultDirName={autopf}\PREP
DefaultGroupName=PREP
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
PrivilegesRequiredOverridesAllowed=dialog
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
LicenseFile={#RepoRoot}\LICENSE
SetupIconFile={#RepoRoot}\docs\prep-app-icon.ico
UninstallDisplayIcon={app}\prep.exe
UninstallDisplayName=PREP
OutputDir={#OutputDirPath}
OutputBaseFilename=PREP-{#ReleaseTag}-windows-x64-setup
Compression=lzma2/ultra64
SolidCompression=yes
WizardStyle=modern
CloseApplications=yes
CloseApplicationsFilter=prep.exe
RestartApplications=yes

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"

[Files]
Source: "{#SourceExe}"; DestDir: "{app}"; DestName: "prep.exe"; Flags: ignoreversion
Source: "{#RepoRoot}\docs\PREP-User-Manual.pdf"; DestDir: "{app}"; Flags: ignoreversion skipifsourcedoesntexist
Source: "{#RepoRoot}\README.md"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#RepoRoot}\LICENSE"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{group}\PREP"; Filename: "{app}\prep.exe"; Comment: "PREP - DJ Library & Set Preparation"
Name: "{group}\PREP User Manual"; Filename: "{app}\PREP-User-Manual.pdf"; Comment: "PREP Printable PDF User Manual"
Name: "{group}\{cm:UninstallProgram,PREP}"; Filename: "{uninstallexe}"
Name: "{autodesktop}\PREP"; Filename: "{app}\prep.exe"; Tasks: desktopicon; Comment: "PREP - DJ Library & Set Preparation"

[Run]
Filename: "{app}\prep.exe"; Description: "{cm:LaunchProgram,PREP}"; Flags: nowait postinstall skipifsilent

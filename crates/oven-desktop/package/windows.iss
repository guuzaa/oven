#ifndef BuildDir
#define BuildDir "..\..\..\target\release"
#endif
[Setup]
AppId=io.github.guuzaa.oven
AppName=Oven
AppVersion={#AppVersion}
DefaultDirName={localappdata}\Programs\Oven
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
OutputDir={#BuildDir}
OutputBaseFilename=Oven-Windows-x64
SetupIconFile=Oven.ico
UninstallDisplayIcon={app}\Oven.exe
WizardStyle=modern
#ifdef Signed
SignTool=oven
SignedUninstaller=yes
#endif

[Files]
Source: "{#BuildDir}\oven-desktop.exe"; DestDir: "{app}"; DestName: "Oven.exe"; Flags: ignoreversion

[Icons]
Name: "{userprograms}\Oven"; Filename: "{app}\Oven.exe"

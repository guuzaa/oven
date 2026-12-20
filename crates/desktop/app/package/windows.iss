#ifndef BuildDir
#define BuildDir "..\..\..\..\target\release"
#endif
[Setup]
AppId=io.github.guuzaa.oven
AppName=Oven
AppVersion={#AppVersion}
DefaultDirName={localappdata}\Programs\Oven
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
#if AppArch == "arm64"
ArchitecturesAllowed=arm64
ArchitecturesInstallIn64BitMode=arm64
#else
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
#endif
OutputDir={#BuildDir}
OutputBaseFilename=Oven-Windows-{#AppArch}
SetupIconFile=Oven.ico
UninstallDisplayIcon={app}\Oven.exe
WizardStyle=modern
ChangesEnvironment=yes
#ifdef Signed
SignTool=oven
SignedUninstaller=yes
#endif

[Tasks]
Name: "addtopath"; Description: "Add the Oven CLI to my PATH (restart terminal)"

[Files]
Source: "{#BuildDir}\oven.exe"; DestDir: "{app}\bin"; Flags: ignoreversion
Source: "{#BuildDir}\oven-desktop.exe"; DestDir: "{app}"; DestName: "Oven.exe"; Flags: ignoreversion

[Icons]
Name: "{userprograms}\Oven"; Filename: "{app}\Oven.exe"

[Run]
Filename: "{app}\Oven.exe"; Flags: nowait; Check: IsOvenUpdate

[Code]
const
  OvenKey = 'Software\guuzaa\Oven';

function IsOvenUpdate: Boolean;
begin
  Result := ExpandConstant('{param:OVENUPDATE|0}') = '1';
end;

procedure CurStepChanged(Step: TSetupStep);
var
  Bin, Current: String;
begin
  if (Step <> ssPostInstall) or not WizardIsTaskSelected('addtopath') then exit;
  Bin := ExpandConstant('{app}\bin');
  if Pos(';', Bin) <> 0 then exit;
  if RegValueExists(HKCU, 'Environment', 'Path') and
     not RegQueryStringValue(HKCU, 'Environment', 'Path', Current) then exit;
  if Pos(';' + Lowercase(Bin) + ';', ';' + Lowercase(Current) + ';') <> 0 then exit;
  if Current <> '' then Current := Current + ';';
  if RegWriteExpandStringValue(HKCU, 'Environment', 'Path', Current + Bin) then
    RegWriteStringValue(HKCU, OvenKey, 'AddedPath', Bin);
end;

procedure CurUninstallStepChanged(Step: TUninstallStep);
var
  Bin, Current: String;
begin
  if Step <> usUninstall then exit;
  if not RegQueryStringValue(HKCU, OvenKey, 'AddedPath', Bin) then exit;
  if Bin <> ExpandConstant('{app}\bin') then exit;
  if RegQueryStringValue(HKCU, 'Environment', 'Path', Current) then begin
    Current := ';' + Current + ';';
    if StringChangeEx(Current, ';' + Bin + ';', ';', True) > 0 then
      RegWriteExpandStringValue(HKCU, 'Environment', 'Path', Copy(Current, 2, Length(Current) - 2));
  end;
  RegDeleteValue(HKCU, OvenKey, 'AddedPath');
  RegDeleteKeyIfEmpty(HKCU, OvenKey);
end;

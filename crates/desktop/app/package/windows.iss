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
CloseApplications=no
RestartApplications=no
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
Filename: "{app}\Oven.exe"; Parameters: "{code:UpdateArguments}"; Flags: nowait; Check: IsOvenUpdate; AfterInstall: RecordLaunch

[Code]
const
  OvenKey = 'Software\guuzaa\Oven';
  CLIFile = '{app}\bin\oven.exe';
  QuitHelp = 'Finish active tasks, quit Desktop with Ctrl+Q (closing the window leaves it in the tray) and exit all Oven terminals. ';
  OpenReadWriteExclusive = $0012;

function IsOvenUpdate: Boolean;
begin
  Result := ExpandConstant('{param:OVENUPDATE|0}') = '1';
end;

function UpdateArguments(Param: String): String;
begin
#ifdef OvenWindowCheck
  Result := '--window-check "' + ExpandConstant('{param:OVENPROJECT}') + '"';
#else
  Result := '';
#endif
end;

procedure RecordLaunch;
begin
  Log('Launched updated Oven Desktop');
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
var
  Helper: String;
  Code: Integer;
begin
  Result := '';
  if not DirExists(ExpandConstant('{app}')) then exit;

  { Match the full entry because Desktop and the CLI share the same file name. }
  ExtractTemporaryFiles(CLIFile);
  Helper := ExpandConstant('{tmp}\') + CLIFile;
  if not Exec(Helper, 'prepare-install "' + ExpandConstant('{app}') + '"',
              ExpandConstant('{tmp}'), SW_HIDE, ewWaitUntilTerminated, Code) then begin
    Result := 'Cannot check the Oven installation. ' + SysErrorMessage(Code);
    exit;
  end;
  case Code of
    0: exit;
    10: Result := QuitHelp + 'Then retry installation.';
    11: Result := QuitHelp + 'Run the previous version of "oven stop-server", then retry.';
    12: Result := 'The Oven service did not respond in time. ' + QuitHelp + 'Retry when the service has exited.';
    13: Result := 'Access denied. Check write permissions for the Oven installation and close programs using its files.';
    14: Result := 'An Oven executable is still in use. ' + QuitHelp + 'Close programs using the files and retry.';
  else
    Result := 'Cannot verify the Oven service. ' + QuitHelp + 'Run "oven stop-server" and retry.';
  end;
  Log(Format('Oven preflight failed (%d). %s', [Code, Result]));
end;

function Available(const Path: String): Boolean;
var
  Stream: TFileStream;
begin
  Result := True;
  if not FileExists(Path) then exit;
  try
    Stream := TFileStream.Create(Path, OpenReadWriteExclusive);
    Stream.Free;
  except
    Log('Cannot open ' + Path + ' exclusively: ' + GetExceptionMessage);
    Result := False;
  end;
end;

function FileHelp: String;
begin
  Result := 'An Oven executable is in use or cannot be changed. ' + QuitHelp + 'Run "oven stop-server", check file permissions and retry.';
end;

function FilesAvailable: Boolean;
begin
  Result := Available(ExpandConstant('{app}\Oven.exe')) and Available(ExpandConstant(CLIFile));
end;

function InitializeUninstall: Boolean;
begin
  Result := FilesAvailable;
  if not Result then SuppressibleMsgBox(FileHelp, mbError, MB_OK, IDOK);
end;

procedure CurStepChanged(Step: TSetupStep);
var
  Bin, Current: String;
begin
  { A client could have opened after PrepareToInstall returned. }
  if (Step = ssInstall) and not FilesAvailable then RaiseException(FileHelp);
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

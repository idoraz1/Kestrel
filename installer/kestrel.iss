; Kestrel's installer (Inno Setup 6). The release workflow builds it with
;   ISCC.exe /DAppVersion=0.1.0 installer\kestrel.iss      from dist\app (kestrel.exe, licences) into dist\
; It installs for the current user only, so nothing asks for admin rights.
;
; Updates (src/update.rs): Kestrel downloads the next Setup.exe, checks its SHA-256, runs
;   Setup.exe /SILENT /SUPPRESSMSGBOXES /NORESTART /SP- /CURRENTUSER /RELAUNCH
; and closes. Setup waits until kestrel.exe is free, replaces it and opens it again. install.ini tells
; Kestrel that it was installed this way.

#ifndef AppVersion
  #error Pass /DAppVersion=x.y.z
#endif
#ifndef SourceDir
  #define SourceDir "..\dist\app"
#endif
#ifndef OutputDir
  #define OutputDir "..\dist"
#endif
; Never change it: Windows and src/update.rs know the installed Kestrel by this id.
#define AppGuid "AAE66DE0-835D-4A67-A4E4-2D76E9F8D35A"
#define Repo "https://github.com/idoraz1/Kestrel"

[Setup]
AppId={{{#AppGuid}}
AppName=Kestrel
AppVersion={#AppVersion}
AppVerName=Kestrel {#AppVersion}
AppPublisher=Kestrel contributors
AppPublisherURL={#Repo}
AppSupportURL={#Repo}/issues
AppUpdatesURL={#Repo}/releases
AppCopyright=Copyright (C) 2026 Kestrel contributors. GNU GPL v3.
VersionInfoVersion={#AppVersion}.0
VersionInfoProductName=Kestrel
VersionInfoDescription=Kestrel Setup
PrivilegesRequired=lowest
DefaultDirName={autopf}\Kestrel
DisableProgramGroupPage=yes
DisableDirPage=auto
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0.17763
WizardStyle=modern
SetupIconFile=..\assets\kestrel.ico
UninstallDisplayIcon={app}\kestrel.exe
UninstallDisplayName=Kestrel
Compression=lzma2/max
SolidCompression=yes
OutputDir={#OutputDir}
OutputBaseFilename=Kestrel-{#AppVersion}-Setup
SetupMutex=KestrelSetup{#AppGuid}
; Closing is done by asking (below): Kestrel may be set to stay beside the clock when its window closes.
CloseApplications=no
RestartApplications=no
SetupLogging=yes

[Languages]
Name: "en"; MessagesFile: "compiler:Default.isl"
#if FileExists(AddBackslash(CompilerPath) + "Languages\Hebrew.isl")
Name: "he"; MessagesFile: "compiler:Languages\Hebrew.isl"
#endif

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked

[Files]
Source: "{#SourceDir}\*"; DestDir: "{app}"; Flags: ignoreversion

[INI]
Filename: "{app}\install.ini"; Section: "Kestrel"; Key: "AppId"; String: "{#AppGuid}"

[UninstallDelete]
Type: files; Name: "{app}\install.ini"
Type: filesandordirs; Name: "{userappdata}\Kestrel\updates"

[Icons]
Name: "{autoprograms}\Kestrel"; Filename: "{app}\kestrel.exe"; WorkingDir: "{app}"
Name: "{autodesktop}\Kestrel"; Filename: "{app}\kestrel.exe"; WorkingDir: "{app}"; Tasks: desktopicon

[Run]
Filename: "{app}\kestrel.exe"; Description: "{cm:LaunchProgram,Kestrel}"; Flags: nowait postinstall skipifsilent
Filename: "{app}\kestrel.exe"; WorkingDir: "{app}"; Flags: nowait; Check: ShouldRelaunch

[Code]
{ An update started by Kestrel itself: open it again at the end. }
function ShouldRelaunch(): Boolean;
var
  I: Integer;
begin
  Result := False;
  if not WizardSilent then Exit;
  for I := 1 to ParamCount do
    if CompareText(ParamStr(I), '/RELAUNCH') = 0 then Result := True;
end;

{ Windows refuses to open a running program for writing. }
function InUse(const Exe: String): Boolean;
var
  F: TFileStream;
begin
  Result := False;
  if not FileExists(Exe) then Exit;
  try
    F := TFileStream.Create(Exe, fmOpenReadWrite or fmShareExclusive);
    F.Free;
  except
    Result := True;
  end;
end;

{ Kestrel is never killed. A silent install waits for it for up to 90 seconds; otherwise you're asked to close it. }
function Closed(Silent: Boolean): Boolean;
var
  Exe: String;
  I: Integer;
begin
  Exe := ExpandConstant('{app}\kestrel.exe');
  if Silent then
    for I := 1 to 360 do
    begin
      if not InUse(Exe) then break;
      Sleep(250);
    end
  else
    while InUse(Exe) do
      if MsgBox('Kestrel is still open.' + #13#10#13#10 + 'Close it (also beside the clock: right-click its icon, then Quit) and click Retry.', mbError, MB_RETRYCANCEL) <> IDRETRY then break;
  Result := not InUse(Exe);
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
begin
  Result := '';
  if not Closed(WizardSilent) then Result := 'Kestrel is still open. Close it and run Setup again.';
end;

function InitializeUninstall(): Boolean;
begin
  Result := Closed(UninstallSilent);
end;

{ Your messages stay unless you say otherwise; a silent uninstall never deletes them. }
procedure CurUninstallStepChanged(Step: TUninstallStep);
begin
  if (Step = usPostUninstall) and not UninstallSilent and DirExists(ExpandConstant('{userappdata}\Kestrel')) then
    if MsgBox('Also delete the messages, files and settings Kestrel keeps on this computer?' + #13#10#13#10 +
              ExpandConstant('{userappdata}\Kestrel') + #13#10#13#10 +
              'Your phone keeps its messages. Remove "Kestrel" there too, under Linked devices.' + #13#10 +
              'Choose No if you may install Kestrel again.', mbConfirmation, MB_YESNO or MB_DEFBUTTON2) = IDYES then
      DelTree(ExpandConstant('{userappdata}\Kestrel'), True, True, True);
end;

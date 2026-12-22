; Per-user installer: no admin prompt. Build it with installer\build.ps1.
#ifndef AppVersion
  #error Pass /DAppVersion=x.y.z (installer\build.ps1 does this)
#endif
#define AppName "Game Stat Monitor"
#define AppExe "GameStatMonitor.exe"

[Setup]
AppId={{6B0E5B0D-2C0B-4B53-9B7A-5B3C0F6E1D27}
AppName={#AppName}
AppVersion={#AppVersion}
AppVerName={#AppName} {#AppVersion}
AppPublisher=Game Stat Monitor contributors
DefaultDirName={localappdata}\Programs\Game Stat Monitor
PrivilegesRequired=lowest
DisableDirPage=auto
; Uninstalling can keep the settings, so an existing folder is normal.
DirExistsWarning=no
DisableProgramGroupPage=yes
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0
OutputDir=..\target\installer
OutputBaseFilename=GameStatMonitor-Setup-{#AppVersion}
SetupIconFile=..\assets\icon.ico
UninstallDisplayIcon={app}\{#AppExe}
UninstallDisplayName={#AppName}
; Dark with the app's logo, like the setup questions that follow.
WizardStyle=modern dark
WizardImageFile=welcome.png
WizardSmallImageFile=..\assets\icon.png
DisableWelcomePage=no
DisableReadyPage=yes
Compression=lzma2
SolidCompression=yes
; The app's own processes are stopped in the code below.
CloseApplications=no

[Tasks]
Name: desktopicon; Description: "Add a desktop shortcut"; Flags: unchecked

[Files]
Source: "..\target\package\release\{#AppExe}"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\LICENSE"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\{#AppName}"; Filename: "{app}\{#AppExe}"
Name: "{autodesktop}\{#AppName}"; Filename: "{app}\{#AppExe}"; Tasks: desktopicon

[Registry]
; Run on the power-saving GPU, so the fast one stays with the game.
Root: HKCU; Subkey: "Software\Microsoft\DirectX\UserGpuPreferences"; ValueType: string; ValueName: "{app}\{#AppExe}"; ValueData: "GpuPreference=1;"; Flags: uninsdeletevalue
; The setup questions decide whether the watcher starts with Windows; uninstalling removes it.
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueType: none; ValueName: "{#AppName}"; Flags: uninsdeletevalue dontcreatekey

[Run]
; First install: go straight on to the setup questions.
Filename: "{app}\{#AppExe}"; Parameters: "--setup"; Check: FirstInstall; Flags: nowait skipifsilent
; Update: start the watcher again if the user has it on.
Filename: "{app}\{#AppExe}"; Parameters: "--resume"; Check: not FirstInstall; Flags: nowait
Filename: "{app}\{#AppExe}"; Description: "Open {#AppName}"; Check: not FirstInstall; Flags: nowait postinstall skipifsilent unchecked

[Code]
{ Stop only the copy in the install folder; another copy elsewhere is left alone. }
procedure StopApp;
var
  Loc, Wmi, List, P: Variant;
  I: Integer;
  Path: String;
begin
  try
    Loc := CreateOleObject('WbemScripting.SWbemLocator');
    Wmi := Loc.ConnectServer('.', 'root\CIMV2');
    List := Wmi.ExecQuery('SELECT * FROM Win32_Process WHERE Name = ''{#AppExe}''');
    for I := 0 to List.Count - 1 do
    begin
      P := List.ItemIndex(I);
      if not VarIsNull(P.ExecutablePath) then
      begin
        Path := P.ExecutablePath;
        if CompareText(Path, ExpandConstant('{app}\{#AppExe}')) = 0 then
          P.Terminate(0);
      end;
    end;
    Sleep(700);
  except
    Log('Could not stop the app: ' + GetExceptionMessage);
  end;
end;

var
  Fresh: Boolean;

function FirstInstall: Boolean;
begin
  Result := Fresh;
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
begin
  StopApp;
  { Decided before the app can write its settings. }
  Fresh := not FileExists(ExpandConstant('{app}\settings.txt'));
  Result := '';
end;

procedure CurUninstallStepChanged(Step: TUninstallStep);
begin
  if Step = usUninstall then
    StopApp;
  if (Step = usPostUninstall) and DirExists(ExpandConstant('{app}')) then
    if SuppressibleMsgBox('Also delete your settings and benchmark results?', mbConfirmation, MB_YESNO or MB_DEFBUTTON2, IDNO) = IDYES then
    begin
      DeleteFile(ExpandConstant('{app}\settings.txt'));
      DeleteFile(ExpandConstant('{app}\layout.txt'));
      DelTree(ExpandConstant('{app}\benchmarks'), True, True, True);
      RemoveDir(ExpandConstant('{app}'));
    end;
end;

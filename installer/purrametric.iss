; Makes the installer. tools/release/package.ps1 fills in the values:
;
;   ISCC.exe /DAppVersion=0.1.0 /DArch=x64 /DPrograms=<folder> /DThirdParty=<file> purrametric.iss
;
; The audio part goes first, while the old version is still complete. If Windows doesn't take it,
; or if copying fails later, the old one is put back.

#if Arch == "x64"
  ; Not "x64compatible": on Arm the audio engine can't load an x64 DLL.
  #define Systems "x64os"
  #define SetupArch "x64"
#elif Arch == "arm64"
  #define Systems "arm64"
  ; Windows 10 on Arm runs x86 programs, but no x64 ones.
  #define SetupArch "x86"
#else
  #error Pass /DArch=x64 or /DArch=arm64
#endif
#define NumericVersion Pos("-", AppVersion) > 0 ? Copy(AppVersion, 1, Pos("-", AppVersion) - 1) : AppVersion

#define App "Purrametric"
#define Site "https://github.com/TrippleAWap/purrametric"
#define AppExe "purrametric.exe"
#define HostExe "purrametric-host.exe"
#define ApoDll "purrametric_apo.dll"
; Never change this. Windows and every later version find the installation by it.
#define Id "82bc7ff7-0bca-4737-88ba-8c00f7b4be1a"

[Setup]
AppId={{{#Id}}
AppName={#App}
AppVersion={#AppVersion}
AppVerName={#App}
AppPublisher=The Purrametric contributors
AppPublisherURL={#Site}
AppSupportURL={#Site}/issues
AppUpdatesURL={#Site}/releases
VersionInfoVersion={#NumericVersion}
VersionInfoDescription={#App} Setup
UninstallDisplayName={#App}
UninstallDisplayIcon={app}\{#AppExe}
OutputBaseFilename=purrametric-{#AppVersion}-{#Arch}-setup
SetupIconFile=..\apps\purrametric\assets\app.ico
WizardSmallImageFile=..\apps\purrametric\assets\logo.png
WizardStyle=modern dynamic
Compression=lzma2/max
SolidCompression=yes

MinVersion=10.0.19041
SetupArchitecture={#SetupArch}
ArchitecturesAllowed={#Systems}
ArchitecturesInstallIn64BitMode={#Systems}
PrivilegesRequired=admin
; The audio engine loads a DLL from here, so only administrators may be able to write to it.
DefaultDirName={commonpf}\{#App}
DisableDirPage=yes
DisableProgramGroupPage=yes
ShowLanguageDialog=auto

SetupLogging=yes
SetupMutex=Global\{#App}.Setup
AllowCancelDuringInstall=no
CloseApplications=force
RestartApplications=no
RestartIfNeededByRun=no

[Languages]
Name: "English"; MessagesFile: "compiler:Default.isl"
Name: "Arabic"; MessagesFile: "compiler:Languages\Arabic.isl"
Name: "Armenian"; MessagesFile: "compiler:Languages\Armenian.isl"
Name: "BrazilianPortuguese"; MessagesFile: "compiler:Languages\BrazilianPortuguese.isl"
Name: "Bulgarian"; MessagesFile: "compiler:Languages\Bulgarian.isl"
Name: "Catalan"; MessagesFile: "compiler:Languages\Catalan.isl"
Name: "ChineseSimplified"; MessagesFile: "compiler:Languages\ChineseSimplified.isl"
Name: "ChineseTraditional"; MessagesFile: "compiler:Languages\ChineseTraditional.isl"
Name: "Corsican"; MessagesFile: "compiler:Languages\Corsican.isl"
Name: "Czech"; MessagesFile: "compiler:Languages\Czech.isl"
Name: "Danish"; MessagesFile: "compiler:Languages\Danish.isl"
Name: "Dutch"; MessagesFile: "compiler:Languages\Dutch.isl"
Name: "Finnish"; MessagesFile: "compiler:Languages\Finnish.isl"
Name: "French"; MessagesFile: "compiler:Languages\French.isl"
Name: "German"; MessagesFile: "compiler:Languages\German.isl"
Name: "Hebrew"; MessagesFile: "compiler:Languages\Hebrew.isl"
Name: "Hungarian"; MessagesFile: "compiler:Languages\Hungarian.isl"
Name: "Icelandic"; MessagesFile: "compiler:Languages\Icelandic.isl"
Name: "Italian"; MessagesFile: "compiler:Languages\Italian.isl"
Name: "Japanese"; MessagesFile: "compiler:Languages\Japanese.isl"
Name: "Korean"; MessagesFile: "compiler:Languages\Korean.isl"
Name: "Lithuanian"; MessagesFile: "compiler:Languages\Lithuanian.isl"
Name: "Norwegian"; MessagesFile: "compiler:Languages\Norwegian.isl"
Name: "Polish"; MessagesFile: "compiler:Languages\Polish.isl"
Name: "Portuguese"; MessagesFile: "compiler:Languages\Portuguese.isl"
Name: "Russian"; MessagesFile: "compiler:Languages\Russian.isl"
Name: "Slovak"; MessagesFile: "compiler:Languages\Slovak.isl"
Name: "Slovenian"; MessagesFile: "compiler:Languages\Slovenian.isl"
Name: "Spanish"; MessagesFile: "compiler:Languages\Spanish.isl"
Name: "Swedish"; MessagesFile: "compiler:Languages\Swedish.isl"
Name: "Tamil"; MessagesFile: "compiler:Languages\Tamil.isl"
Name: "Thai"; MessagesFile: "compiler:Languages\Thai.isl"
Name: "Turkish"; MessagesFile: "compiler:Languages\Turkish.isl"
Name: "Ukrainian"; MessagesFile: "compiler:Languages\Ukrainian.isl"

[CustomMessages]
ReadyNote=Setup adds an audio effect to Windows. It only touches the devices you turn on in {#App}, and uninstalling takes it out again.
StillRunning={#App} is still running. Close it, then try again.
CopyFailed=The new version couldn't be saved. Check that there is enough space on the drive, then try again.
RegisterFailed=Windows didn't accept the audio part of {#App}. %1
Interrupted=Setup stopped before it was done.
UnregisterFailed=The audio part of {#App} couldn't be taken out of Windows. %1%n%nTry again?
KeepSettings=Do you want to keep your settings and presets, in case you install {#App} again?%n%nWith "No" they are deleted for everyone who is signed in to this PC.

[Tasks]
Name: "startwithwindows"; Description: "{cm:AutoStartProgram,{#App}}"; Check: IsFirstInstall
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; Flags: unchecked; Check: IsFirstInstall

[Dirs]
; The app writes here what the audio engine, which runs as another account, should do.
Name: "{commonappdata}\{#App}\devices"; Permissions: users-modify

[Files]
Source: "{#Programs}\{#ApoDll}"; Flags: dontcopy
Source: "{#Programs}\{#HostExe}"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#Programs}\{#AppExe}"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\LICENSE-MIT"; DestDir: "{app}\licences"; DestName: "LICENSE-MIT.txt"; Flags: ignoreversion
Source: "..\LICENSE-APACHE"; DestDir: "{app}\licences"; DestName: "LICENSE-APACHE.txt"; Flags: ignoreversion
Source: "{#ThirdParty}"; DestDir: "{app}\licences"; DestName: "THIRD-PARTY.md"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\{#App}"; Filename: "{app}\{#AppExe}"
Name: "{autodesktop}\{#App}"; Filename: "{app}\{#AppExe}"; Tasks: desktopicon

[Run]
Filename: "{app}\{#AppExe}"; Description: "{cm:LaunchProgram,{#App}}"; Flags: postinstall nowait skipifsilent

[UninstallDelete]
Type: files; Name: "{app}\setup.log"
; The audio part made these folders before Setup did, so Setup doesn't count them as its own.
Type: dirifempty; Name: "{app}\apo"
Type: dirifempty; Name: "{app}"

[Code]
const
  // apps/purrametric has the same names, see crates/update/src/running.rs.
  RunningMutex = 'Global\{#App}.Running';
  QuitEvent = 'Global\{#App}.Quit';
  EVENT_MODIFY_STATE = $0002;
  AppExitTimeoutMs = 30000;
  PollEveryMs = 100;
  UninstallKey = 'Software\Microsoft\Windows\CurrentVersion\Uninstall\{{#Id}}_is1';

type
  TStage = (stNothingDone, stAudioPartReplaced, stDone);

var
  OldVersion: String;
  Stage: TStage;
  StartsAppAtEnd: Boolean;
  Problem: String;
  DeletesSettings: Boolean;

function OpenEvent(Access: Cardinal; Inherit: BOOL; Name: String): THandle;
external 'OpenEventW@kernel32.dll stdcall';

function SetEvent(Event: THandle): BOOL;
external 'SetEvent@kernel32.dll stdcall';

function ResetEvent(Event: THandle): BOOL;
external 'ResetEvent@kernel32.dll stdcall';

function CloseHandle(Handle: THandle): BOOL;
external 'CloseHandle@kernel32.dll stdcall';

function IsFirstInstall: Boolean;
begin
  Result := OldVersion = '';
end;

function WasStartedByApp: Boolean;
begin
  Result := ExpandConstant('{param:UPDATE|0}') = '1';
end;

function EndApp: Boolean;
var
  Event: THandle;
  WaitedMs: Integer;
begin
  Event := OpenEvent(EVENT_MODIFY_STATE, False, QuitEvent);
  if Event <> 0 then
    SetEvent(Event);
  WaitedMs := 0;
  while CheckForMutexes(RunningMutex) and (WaitedMs < AppExitTimeoutMs) do begin
    Sleep(PollEveryMs);
    WaitedMs := WaitedMs + PollEveryMs;
  end;
  Result := not CheckForMutexes(RunningMutex);
  if Event <> 0 then begin
    // An app that is still there keeps the event, and the next one would end at once.
    ResetEvent(Event);
    CloseHandle(Event);
  end;
end;

// The audio part

// The host writes its log next to itself, in lines like "2026-12-31 23:59:59 failed: reason".
function LogOf(const Host: String): String;
begin
  Result := ExtractFilePath(Host) + 'setup.log';
end;

function LogLength(const LogFile: String): Int64;
begin
  if not FileSize64(LogFile, Result) then
    Result := 0;
end;

function LastLineOfLog(const LogFile: String; OldLength: Int64): String;
var
  Text: AnsiString;
  Lines: TArrayOfString;
  I: Integer;
begin
  Result := '';
  if not LoadStringFromFile(LogFile, Text) then
    exit;
  if Length(Text) >= OldLength then
    Delete(Text, 1, OldLength);
  Lines := StringSplit(Utf8Decode(Text), [#13#10, #10], stExcludeEmpty);
  I := GetArrayLength(Lines);
  if I > 0 then
    Result := Trim(Copy(Lines[I - 1], Length('2026-12-31 23:59:59 ') + 1, MaxInt));
  StringChangeEx(Result, 'failed: ', '', True);
end;

function RunHost(const Host, Arguments: String; var Reason: String): Boolean;
var
  Code: Integer;
  OldLength: Int64;
begin
  OldLength := LogLength(LogOf(Host));
  Reason := '';
  if not Exec(Host, 'admin ' + Arguments, '', SW_HIDE, ewWaitUntilTerminated, Code) then
    Reason := SysErrorMessage(Code)
  else if Code <> 0 then begin
    Reason := LastLineOfLog(LogOf(Host), OldLength);
    if Reason = '' then
      Reason := Format('(%d)', [Code]);
  end;
  Result := Reason = '';
  Log(Format('%s admin %s: code %d. %s', [Host, Arguments, Code, Reason]));
end;

function RegisterAudioPart(const Host, Dll: String; var Reason: String): Boolean;
begin
  Result := RunHost(Host, 'install --apo "' + Dll + '"', Reason);
end;

function AudioFolder(const Version: String): String;
begin
  Result := ExpandConstant('{app}\apo\') + Version;
end;

function AudioDll(const Version: String): String;
begin
  Result := AudioFolder(Version) + '\{#ApoDll}';
end;

// The audio engine may have it loaded. Such a file can't be deleted, but it can be moved. Nothing
// inside of {app} may wait for a restart to be deleted: a new installation could be there by then.
function ClearAway(const Path: String): Boolean;
var
  Away: String;
begin
  Result := not FileExists(Path) or DeleteFile(Path);
  if Result then
    exit;
  Away := GenerateUniqueName(ExpandConstant('{win}\Temp'), '.tmp');
  Result := RenameFile(Path, Away);
  if Result then
    try
      RestartReplace(Away, '');
    except
      Log(Away + ' stays there: ' + GetExceptionMessage);
    end;
end;

procedure DeleteAudioFolder(const Folder: String);
var
  Found: TFindRec;
begin
  if FindFirst(Folder + '\*', Found) then
    try
      repeat
        if Found.Attributes and FILE_ATTRIBUTE_DIRECTORY = 0 then
          ClearAway(Folder + '\' + Found.Name);
      until not FindNext(Found);
    finally
      FindClose(Found);
    end;
  RemoveDir(Folder);
end;

procedure DeleteAudioFoldersExcept(const Version: String);
var
  Found: TFindRec;
begin
  if FindFirst(ExpandConstant('{app}\apo\*'), Found) then
    try
      repeat
        if (Found.Name <> '.') and (Found.Name <> '..') and (Found.Name <> Version) then
          DeleteAudioFolder(AudioFolder(Found.Name));
      until not FindNext(Found);
    finally
      FindClose(Found);
    end;
  RemoveDir(ExpandConstant('{app}\apo'));
end;

function PlaceAudioDll: Boolean;
var
  Source, Target: String;
begin
  ExtractTemporaryFile('{#ApoDll}');
  Source := ExpandConstant('{tmp}\{#ApoDll}');
  Target := AudioDll('{#AppVersion}');
  if FileExists(Target) and (GetSHA256OfFile(Target) = GetSHA256OfFile(Source)) then begin
    Result := True;
    exit;
  end;
  Result := ForceDirectories(AudioFolder('{#AppVersion}'))
    and CopyFile(Source, Target + '.new', False)
    and ClearAway(Target)
    and RenameFile(Target + '.new', Target);
end;

// Anybody may make folders in ProgramData. Whoever made this one would own it, and could point the
// log, which an administrator's process writes, at any other file.
function SecureSharedFolder: Boolean;
var
  Folder: String;
  Code: Integer;
begin
  Folder := ExpandConstant('{commonappdata}\{#App}');
  if not IsFirstInstall and DirExists(Folder) then begin
    Result := True;
    exit;
  end;
  DelTree(Folder, True, True, True);
  // System and administrators may do everything, all others may read.
  Result := CreateDir(Folder)
    and Exec(ExpandConstant('{sys}\icacls.exe'), '"' + Folder + '" /inheritance:r /grant:r'
      + ' *S-1-5-18:(OI)(CI)F *S-1-5-32-544:(OI)(CI)F *S-1-5-32-545:(OI)(CI)RX', '', SW_HIDE,
      ewWaitUntilTerminated, Code)
    and (Code = 0);
  if not Result then
    Log(Folder + ' could not be made safe');
end;

// Installing

function InitializeSetup: Boolean;
begin
  if not RegQueryStringValue(HKLM, UninstallKey, 'DisplayVersion', OldVersion) then
    OldVersion := '';
  Log('Installed before: ' + OldVersion);
  Result := True;
end;

function UpdateReadyMemo(Space, NewLine, MemoUserInfoInfo, MemoDirInfo, MemoTypeInfo,
  MemoComponentsInfo, MemoGroupInfo, MemoTasksInfo: String): String;
begin
  Result := CustomMessage('ReadyNote');
  if MemoTasksInfo <> '' then
    Result := Result + NewLine + NewLine + MemoTasksInfo;
end;

function Keep(const Name: String): Boolean;
var
  Installed: String;
begin
  Installed := ExpandConstant('{app}\') + Name;
  Result := not FileExists(Installed)
    or CopyFile(Installed, ExpandConstant('{tmp}\old-') + Name, False);
end;

procedure PutBack(const Name: String);
var
  Kept: String;
begin
  Kept := ExpandConstant('{tmp}\old-') + Name;
  if FileExists(Kept) and not CopyFile(Kept, ExpandConstant('{app}\') + Name, False) then
    Log(Name + ' could not be put back');
end;

procedure GoBackToOldVersion;
var
  Reason: String;
  IsNewOneUnused: Boolean;
begin
  PutBack('{#AppExe}');
  PutBack('{#HostExe}');
  IsNewOneUnused := True;
  if not IsFirstInstall and FileExists(AudioDll(OldVersion)) then
    IsNewOneUnused := RegisterAudioPart(ExpandConstant('{app}\{#HostExe}'), AudioDll(OldVersion),
      Reason)
  else
    RunHost(ExpandConstant('{tmp}\{#HostExe}'), 'uninstall', Reason);
  // While Windows may still point to it, deleting it would silence the devices that use it.
  if IsNewOneUnused and (OldVersion <> '{#AppVersion}') then
    DeleteAudioFolder(AudioFolder('{#AppVersion}'));
  RemoveDir(ExpandConstant('{app}\apo'));
  RemoveDir(ExpandConstant('{app}'));
  Stage := stNothingDone;
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
var
  Reason: String;
begin
  Result := '';
  // It has ended already when somebody goes back in the wizard and tries again.
  StartsAppAtEnd := StartsAppAtEnd or WasStartedByApp or (CheckForMutexes(RunningMutex) and not WizardSilent);
  if not EndApp then
    Result := CustomMessage('StillRunning')
  else if not Keep('{#AppExe}') or not Keep('{#HostExe}') then
    Result := CustomMessage('CopyFailed')
  else begin
    ExtractTemporaryFile('{#HostExe}');
    Stage := stAudioPartReplaced;
    if not SecureSharedFolder or not PlaceAudioDll then
      Result := CustomMessage('CopyFailed')
    else if not RegisterAudioPart(ExpandConstant('{tmp}\{#HostExe}'),
      AudioDll('{#AppVersion}'), Reason) then
      Result := FmtMessage(CustomMessage('RegisterFailed'), [Reason]);
    if Result <> '' then
      GoBackToOldVersion;
  end;
  Problem := Result;
end;

procedure CurStepChanged(CurStep: TSetupStep);
var
  Code: Integer;
begin
  if CurStep <> ssPostInstall then
    exit;
  Stage := stDone;
  // From here on the last page offers to start the app.
  StartsAppAtEnd := WasStartedByApp;
  DeleteAudioFoldersExcept('{#AppVersion}');
  // Only the app knows how, and it has to happen for this person, not for the administrator.
  if WizardIsTaskSelected('startwithwindows') then
    ExecAsOriginalUser(ExpandConstant('{app}\{#AppExe}'), '--start-with-windows', '', SW_HIDE,
      ewWaitUntilTerminated, Code);
end;

procedure DeinitializeSetup;
var
  Arguments: String;
  Code: Integer;
begin
  if Stage = stAudioPartReplaced then
    GoBackToOldVersion;
  if not StartsAppAtEnd or not FileExists(ExpandConstant('{app}\{#AppExe}')) then
    exit;
  Arguments := '';
  if Stage <> stDone then begin
    if Problem = '' then
      Problem := CustomMessage('Interrupted');
    StringChangeEx(Problem, '"', '''', True);
    StringChangeEx(Problem, #13#10, ' ', True);
    // The space keeps a backslash at the end away from the quote.
    Arguments := '--update-problem "' + Problem + ' "';
  end;
  ExecAsOriginalUser(ExpandConstant('{app}\{#AppExe}'), Arguments, '', SW_SHOWNORMAL, ewNoWait,
    Code);
end;

// Uninstalling

function Asks(const Text: String; Default: Integer): Boolean;
begin
  if UninstallSilent then
    Result := Default = IDYES
  else
    Result := MsgBox(Text, mbConfirmation, MB_YESNO) = IDYES;
end;

procedure UnregisterAudioPart;
var
  Reason: String;
begin
  // Without the DLL, devices that still use it would lose their other effects as well.
  while not RunHost(ExpandConstant('{app}\{#HostExe}'), 'uninstall', Reason) do
    if not Asks(FmtMessage(CustomMessage('UnregisterFailed'), [Reason]), IDNO) then
      Abort;
end;

// Windows only has the folders of people who are signed in at hand.
function FolderOf(const Sid, Name, Usual: String): String;
var
  Profile: String;
begin
  if RegQueryStringValue(HKU, Sid
    + '\Software\Microsoft\Windows\CurrentVersion\Explorer\Shell Folders', Name, Result)
    and (Result <> '') then
    exit;
  if RegQueryStringValue(HKLM, 'Software\Microsoft\Windows NT\CurrentVersion\ProfileList\' + Sid,
    'ProfileImagePath', Profile) and (Profile <> '') then
    Result := Profile + Usual
  else
    Result := '';
end;

procedure DeleteFolderOfApp(const Parent: String);
begin
  if Parent <> '' then
    DelTree(AddBackslash(Parent) + '{#App}', True, True, True);
end;

procedure DeleteTracesOfPeople;
var
  Sids: TArrayOfString;
  Sid: String;
  I: Integer;
begin
  if not RegGetSubkeyNames(HKU, '', Sids) then
    exit;
  for I := 0 to GetArrayLength(Sids) - 1 do begin
    Sid := Sids[I];
    if (Pos('S-1-', Sid) <> 1) or (Pos('_Classes', Sid) > 0) then
      continue;
    RegDeleteValue(HKU, Sid + '\Software\Microsoft\Windows\CurrentVersion\Run', '{#App}');
    RegDeleteValue(HKU, Sid
      + '\Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run', '{#App}');
    DeleteFolderOfApp(FolderOf(Sid, 'Local AppData', '\AppData\Local'));
    if DeletesSettings then
      DeleteFolderOfApp(FolderOf(Sid, 'AppData', '\AppData\Roaming'));
  end;
end;

procedure CurUninstallStepChanged(Step: TUninstallStep);
begin
  case Step of
    usAppMutexCheck:
      while not EndApp do
        if UninstallSilent
          or (MsgBox(CustomMessage('StillRunning'), mbError, MB_RETRYCANCEL) = IDCANCEL) then
          Abort;
    usUninstall: begin
      DeletesSettings := not Asks(CustomMessage('KeepSettings'), IDYES);
      UnregisterAudioPart;
      DeleteAudioFoldersExcept('');
    end;
    usPostUninstall: begin
      DeleteFolderOfApp(ExpandConstant('{commonappdata}'));
      DeleteTracesOfPeople;
    end;
  end;
end;

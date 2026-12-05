; Atlas Voice installer (Inno Setup 6). Build with:  installer\build-installer.bat
; Installs per-user (no admin prompt): the app, Start menu shortcut, and the
; Stream Deck plugin into this user's Stream Deck plugins folder.
;
; Every install (manual or self-update) first closes the app, runs the old
; version's uninstaller, deletes anything left over from older builds (they
; were called DuoMix and Atlas Audio Mixer), and stops if an old file survives.
; Settings in %APPDATA% are kept.

#define AppName "Atlas Voice"
#define AppVersion "0.7.13"
#define PluginDir "{userappdata}\Elgato\StreamDeck\Plugins\com.atlas.voice.sdPlugin"

[Setup]
AppId={{8F6C2B1E-5D4A-4E8B-9C3F-1A2B3C4D5E6F}
AppName={#AppName}
AppVersion={#AppVersion}
AppVerName={#AppName} {#AppVersion}
AppPublisher=Atlas Voice
DefaultDirName={autopf}\{#AppName}
DefaultGroupName={#AppName}
DisableProgramGroupPage=yes
DisableDirPage=yes
PrivilegesRequired=lowest
OutputDir=..\dist
OutputBaseFilename=AtlasVoice-Setup-{#AppVersion}
SetupIconFile=atlas.ico
; What Atlas Voice connects to and how to turn the update check off, shown before installing.
InfoBeforeFile=privacy.txt
UninstallDisplayIcon={app}\atlas.ico
UninstallDisplayName={#AppName}
Compression=lzma2/ultra64
SolidCompression=yes
LZMAUseSeparateProcess=yes
WizardStyle=modern
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0
; Always the current folder, never the previous version's.
UsePreviousAppDir=no
UsePreviousGroup=no
CloseApplications=force
RestartApplications=no

[Tasks]
Name: "streamdeck"; Description: "Install the Stream Deck plugin"
Name: "desktopicon"; Description: "Create a desktop shortcut"; Flags: unchecked

[Files]
Source: "..\dist\AtlasVoice.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "atlas.ico"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\README.md"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\streamdeck\com.atlas.voice.sdPlugin\*"; DestDir: "{#PluginDir}"; Flags: ignoreversion recursesubdirs createallsubdirs; Tasks: streamdeck

[Icons]
Name: "{group}\{#AppName}"; Filename: "{app}\AtlasVoice.exe"; IconFilename: "{app}\atlas.ico"
Name: "{group}\Atlas Voice guide"; Filename: "{app}\README.md"
Name: "{group}\Uninstall {#AppName}"; Filename: "{uninstallexe}"
Name: "{autodesktop}\{#AppName}"; Filename: "{app}\AtlasVoice.exe"; IconFilename: "{app}\atlas.ico"; Tasks: desktopicon

[Run]
; Self-update: the app runs this installer with /SILENT /RELAUNCH=1, then exits.
Filename: "{app}\AtlasVoice.exe"; Flags: nowait runasoriginaluser; Check: ShouldRelaunch
Filename: "{app}\AtlasVoice.exe"; Description: "Start Atlas Voice"; Flags: nowait postinstall skipifsilent
Filename: "{cmd}"; Parameters: "/c taskkill /im StreamDeck.exe /f >nul 2>&1 & ping -n 3 127.0.0.1 >nul & start """" ""{code:StreamDeckExe}"""; Description: "Restart Stream Deck to load the plugin"; Flags: postinstall runhidden nowait skipifsilent; Tasks: streamdeck; Check: StreamDeckInstalled
Filename: "https://vb-audio.com/Cable/"; Description: "Open the VB-Audio Virtual Cable website (needed for the Discord and OBS outputs)"; Flags: postinstall shellexec nowait unchecked skipifsilent

[UninstallDelete]
Type: filesandordirs; Name: "{#PluginDir}"
Type: filesandordirs; Name: "{app}"

[Code]
const
  AppIdKey = 'Software\Microsoft\Windows\CurrentVersion\Uninstall\{8F6C2B1E-5D4A-4E8B-9C3F-1A2B3C4D5E6F}_is1';
  PluginsRoot = '{userappdata}\Elgato\StreamDeck\Plugins\';

procedure RunHidden(const Exe, Params: String);
var
  Code: Integer;
begin
  Exec(Exe, Params, '', SW_HIDE, ewWaitUntilTerminated, Code);
end;

procedure KillOldApps;
var
  I, Code: Integer;
begin
  { Close Atlas Voice (and older builds) and wait until it has really exited:
    taskkill returns 128 once no such process is left. No /t: the app may be
    the one that started this installer, and /t would close the installer too. }
  for I := 1 to 20 do
  begin
    Exec(ExpandConstant('{sys}\taskkill.exe'), '/f /im AtlasVoice.exe /im DuoMix.exe /im AtlasAudioMixer.exe', '', SW_HIDE, ewWaitUntilTerminated, Code);
    if Code = 128 then break;
    Sleep(500);
  end;
  Sleep(300);
end;

{ Only folders that ever belonged to this app, so deleting them is safe. }
function IsOurDir(Dir: String): Boolean;
var
  N: String;
begin
  N := Lowercase(ExtractFileName(RemoveBackslashUnlessRoot(Dir)));
  Result := (N = 'atlas voice') or (N = 'duomix') or (N = 'atlas audio mixer') or (N = 'atlasaudiomixer') or (N = 'atlasvoice');
end;

{ Run the previous version's own uninstaller and wait for it to finish. }
procedure UninstallPrevious(Root: Integer);
var
  Cmd, Loc: String;
  I: Integer;
begin
  if not RegQueryStringValue(Root, AppIdKey, 'UninstallString', Cmd) then
    exit;
  Loc := '';
  RegQueryStringValue(Root, AppIdKey, 'InstallLocation', Loc);
  { Same folder as this install: upgrade in place instead (no uninstall first),
    so a failed update can never leave you without Atlas Voice. }
  if (Loc <> '') and (CompareText(RemoveBackslashUnlessRoot(Loc), RemoveBackslashUnlessRoot(ExpandConstant('{app}'))) = 0) then
  begin
    Log('Previous version is in the same folder: upgrading in place');
    exit;
  end;
  Cmd := RemoveQuotes(Cmd);
  Log('Removing previous version: ' + Cmd);
  if FileExists(Cmd) then
  begin
    RunHidden(Cmd, '/VERYSILENT /SUPPRESSMSGBOXES /NORESTART');
    { The uninstaller hands off to a temp copy of itself; wait until it's done. }
    for I := 1 to 60 do
    begin
      if not FileExists(Cmd) then break;
      Sleep(500);
    end;
  end;
  RegDeleteKeyIncludingSubkeys(Root, AppIdKey);
  if (Loc <> '') and IsOurDir(Loc) then
    DelTree(RemoveBackslashUnlessRoot(Loc), True, True, True);
end;

procedure RemoveName(const Name: String);
begin
  DelTree(ExpandConstant('{localappdata}\Programs\') + Name, True, True, True);
  DelTree(ExpandConstant('{userprograms}\') + Name, True, True, True);
  DeleteFile(ExpandConstant('{userdesktop}\') + Name + '.lnk');
end;

procedure RemoveLeftovers;
begin
  RemoveName('DuoMix');
  RemoveName('Atlas Audio Mixer');
  RemoveName('AtlasAudioMixer');
  { The current "Atlas Voice" folder is upgraded in place, not deleted. }
  DelTree(ExpandConstant(PluginsRoot + 'com.duomix.audio.sdPlugin'), True, True, True);
  DelTree(ExpandConstant(PluginsRoot + 'com.atlas.audiomixer.sdPlugin'), True, True, True);
  DelTree(ExpandConstant('{#PluginDir}'), True, True, True);
end;

{ Path of any old file that's still there, or '' when everything is gone. }
function OldFileLeft: String;
var
  F: array of String;
  I: Integer;
begin
  Result := '';
  { Only older builds' files: the current app and plugin are replaced in place. }
  SetArrayLength(F, 4);
  F[0] := ExpandConstant('{localappdata}\Programs\DuoMix\DuoMix.exe');
  F[1] := ExpandConstant('{localappdata}\Programs\Atlas Audio Mixer\AtlasAudioMixer.exe');
  F[2] := ExpandConstant(PluginsRoot + 'com.duomix.audio.sdPlugin\manifest.json');
  F[3] := ExpandConstant(PluginsRoot + 'com.atlas.audiomixer.sdPlugin\manifest.json');
  for I := 0 to GetArrayLength(F) - 1 do
    if FileExists(F[I]) then
      Result := F[I];
end;

{ Before anything is copied: close the app, uninstall every older version,
  delete what's left, and refuse to continue if any old file survives. }
function PrepareToInstall(var NeedsRestart: Boolean): String;
var
  Attempt: Integer;
begin
  Result := '';
  for Attempt := 1 to 3 do
  begin
    KillOldApps;
    UninstallPrevious(HKCU);
    if IsAdmin then
    begin
      UninstallPrevious(HKLM64);
      UninstallPrevious(HKLM32);
    end;
    RemoveLeftovers;
    if OldFileLeft = '' then
      exit;
    Sleep(1500);
  end;
  Result := 'The previous version of Atlas Voice could not be fully removed (' + OldFileLeft + ' is still there). Close Atlas Voice and Stream Deck, then run this installer again.';
end;

function ShouldRelaunch: Boolean;
begin
  Result := ExpandConstant('{param:RELAUNCH|0}') = '1';
end;

function StreamDeckExe(Param: String): String;
begin
  Result := ExpandConstant('{commonpf64}\Elgato\StreamDeck\StreamDeck.exe');
end;

function StreamDeckInstalled: Boolean;
begin
  Result := FileExists(StreamDeckExe(''));
end;

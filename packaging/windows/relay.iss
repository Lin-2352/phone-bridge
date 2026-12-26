; Relay installer (Inno Setup 6). Run scripts\make-portable.ps1 first (it writes dist\Relay\THIRD_PARTY.txt).
; Build: iscc /DAppVersion=0.3.0 /DSourceExe=..\..\target\release\pb-tray.exe packaging\windows\relay.iss
;
; Per-user by default: no administrator prompt, installs under the user's own Programs folder, adds a Start menu
; entry and an uninstaller. The portable zip stays the way to run Relay without installing.
;
; The Windows Firewall rule: Relay needs to receive UDP from the phone on the Private profile. A rule can only be
; added by an administrator, so it is added only when the person chose "install for all users" (the installer then
; asks Windows for elevation). A per-user install adds no rule; Windows asks once, the first time Relay starts, and
; the person picks "Private networks". The rule covers this one program, UDP only, Private profile only, inbound
; only, and is removed on uninstall. It is never added for Public or Domain networks.

#ifndef AppVersion
  #define AppVersion "0.0.0"
#endif
#ifndef SourceExe
  #define SourceExe "..\..\target\release\pb-tray.exe"
#endif

[Setup]
AppId={{B7E5A2D4-3C1F-4E8B-9A6D-52C0D1F7E8A3}
AppName=Relay
AppVersion={#AppVersion}
AppPublisher=Relay
DefaultDirName={autopf}\Relay
DefaultGroupName=Relay
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
PrivilegesRequiredOverridesAllowed=dialog
OutputDir=..\..\dist
OutputBaseFilename=Relay-{#AppVersion}-windows-x64-setup
Compression=lzma2
SolidCompression=yes
WizardStyle=modern
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
UninstallDisplayIcon={app}\Relay.exe
; The single-instance mutex (main.rs): Setup and Uninstall ask for a running Relay to be closed.
AppMutex=PhoneBridgeTray
LicenseFile=..\..\License\LICENSE-MIT

[Files]
Source: "{#SourceExe}"; DestDir: "{app}"; DestName: "Relay.exe"; Flags: ignoreversion
Source: "..\..\License\LICENSE-APACHE"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\License\LICENSE-MIT"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\portable\README.txt"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\dist\Relay\THIRD_PARTY.txt"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{group}\Relay"; Filename: "{app}\Relay.exe"

[Run]
; Only an administrator install adds the rule (see the top of this file).
Filename: "{sys}\netsh.exe"; \
  Parameters: "advfirewall firewall add rule name=""Relay"" dir=in action=allow program=""{app}\Relay.exe"" protocol=UDP profile=private enable=yes"; \
  Flags: runhidden; Check: IsAdminInstallMode; StatusMsg: "Allowing Relay on Private networks..."
Filename: "{app}\Relay.exe"; Description: "Start Relay"; Flags: nowait postinstall skipifsilent

[UninstallRun]
; If the webcam was set up, uninstalling takes it away too; a camera another copy of Relay set up, and that copy still there, stays.
Filename: "{app}\Relay.exe"; Parameters: "--unregister-camera"; Flags: runhidden skipifdoesntexist; RunOnceId: "RelayCamera"
Filename: "{sys}\netsh.exe"; \
  Parameters: "advfirewall firewall delete rule name=""Relay"" program=""{app}\Relay.exe"""; \
  Flags: runhidden; RunOnceId: "RelayFirewallRule"; Check: IsAdminInstallMode

[Code]
const
  RunKey = 'Software\Microsoft\Windows\CurrentVersion\Run';
  // The activator id in toast.rs and the camera id in pb-camera-source.
  ToastKey = 'Software\Classes\CLSID\{72C4C623-EA97-46EA-8C4D-5DE9E1F8582D}';
  CameraKey = 'Software\Classes\CLSID\{B8A7C1E2-5D3F-4A91-8E6B-2C4D9F0A7B13}';

// Whether a path or command line (quoted or not) starts inside the folder being uninstalled.
function IsOurs(Value: String): Boolean;
begin
  Value := Trim(Value);
  if Copy(Value, 1, 1) = '"' then
    Delete(Value, 1, 1);
  Result := Pos(Lowercase(AddBackslash(ExpandConstant('{app}'))), Lowercase(Value)) = 1;
end;

procedure RemoveRunValue(Name: String);
var
  Value: String;
begin
  if RegQueryStringValue(HKCU, RunKey, Name, Value) and IsOurs(Value) then
    RegDeleteValue(HKCU, RunKey, Name);
end;

// A shortcut is removed only if its target can be read and is inside {app}.
procedure RemoveLink(Path: String);
var
  Shell, Link: Variant;
  Target: String;
begin
  if not FileExists(Path) then
    exit;
  try
    Shell := CreateOleObject('WScript.Shell');
    Link := Shell.CreateShortcut(Path);
    Target := Link.TargetPath;
  except
    Log('Left in place, could not read ' + Path + ': ' + GetExceptionMessage);
    exit;
  end;
  if IsOurs(Target) then
    DeleteFile(Path);
end;

// What Relay itself made outside {app}: autostart, Send to, the notification shortcut and its class.
procedure RemoveOwnEntries;
var
  Value: String;
begin
  RemoveRunValue('Relay');
  RemoveRunValue('Phone Bridge');
  RemoveLink(ExpandConstant('{userappdata}\Microsoft\Windows\SendTo\Relay.lnk'));
  RemoveLink(ExpandConstant('{userappdata}\Microsoft\Windows\SendTo\Phone Bridge.lnk'));
  RemoveLink(ExpandConstant('{userappdata}\Microsoft\Windows\Start Menu\Programs\Relay.lnk'));
  RemoveLink(ExpandConstant('{userappdata}\Microsoft\Windows\Start Menu\Programs\Phone Bridge.lnk'));
  if RegQueryStringValue(HKCU, ToastKey + '\LocalServer32', '', Value) and IsOurs(Value) then
    RegDeleteKeyIncludingSubkeys(HKCU, ToastKey);
end;

// Removing the webcam needs an administrator: an all-users uninstall already is one ([UninstallRun]);
// a per-user one asks Windows once, and only when the camera is installed.
procedure RemoveCameraElevated;
var
  Code: Integer;
begin
  if IsAdmin or UninstallSilent or not RegKeyExists(HKLM64, CameraKey) then
    exit;
  if not ShellExec('runas', ExpandConstant('{app}\Relay.exe'), '--unregister-camera', '', SW_HIDE,
    ewWaitUntilTerminated, Code) or (Code <> 0) then
    MsgBox('The Relay webcam was not removed (code ' + IntToStr(Code) + ').', mbInformation, MB_OK);
end;

// Only Relay's own two folders under each name; received files and a log folder you chose stay.
function DeleteData(Name: String): Boolean;
var
  Base: String;
begin
  Base := ExpandConstant('{localappdata}\') + Name;
  Result := True;
  if DirExists(Base + '\tray') then
    Result := DelTree(Base + '\tray', True, True, True);
  if DirExists(Base + '\logs') then
    Result := DelTree(Base + '\logs', True, True, True) and Result;
  RemoveDir(Base);
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
var
  Gone: Boolean;
begin
  if CurUninstallStep = usUninstall then
  begin
    RemoveCameraElevated;
    RemoveOwnEntries;
  end;
  // A silent uninstall keeps the data.
  if (CurUninstallStep = usPostUninstall) and not UninstallSilent then
    if MsgBox('Also delete Relay''s settings, keys and history?', mbConfirmation,
      MB_YESNO or MB_DEFBUTTON2) = IDYES then
    begin
      Gone := DeleteData('Relay');
      Gone := DeleteData('PhoneBridge') and Gone;
      // A data folder beside the program (portable mode) may also hold files of your own: it is named, not deleted.
      if DirExists(ExpandConstant('{app}\data')) then
        MsgBox('This folder was left in place. Delete it yourself if it holds only Relay''s files:' + #13#10
          + ExpandConstant('{app}\data'), mbInformation, MB_OK);
      if not Gone then
        MsgBox('Some of Relay''s data could not be deleted. It is in the Relay and PhoneBridge folders under '
          + ExpandConstant('{localappdata}') + '.', mbInformation, MB_OK);
    end;
end;

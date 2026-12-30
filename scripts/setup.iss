; The installer. package.ps1 builds it: ISCC /DVersion=<version> /DStage=<folder with the program> /O<output folder> setup.iss
;
; Installs for the current user, so nothing asks for an administrator. Started again, also by the app's own update, it replaces the program without asking anything.

#define Name "Karfunkel"
#define Url "https://github.com/rabakilgur/karfunkel"
#define Types "3g2 3gp aac ac3 aiff ape asf avi divx dts dv eac3 f4v flac flv m2t m2ts m4a m4b m4v mka mkv mov mp2 mp3 mp4 mpeg mpg mpv mts mxf oga ogg ogm ogv opus rm rmvb ts tta vob wav webm wma wmv wv y4m"

[Setup]
; Also the name of the registry key by which Windows and later versions find the installation, so it must never change.
AppId={#Name}
AppName={#Name}
AppVersion={#Version}
AppVerName={#Name}
AppPublisher=Robin Uhl
AppPublisherURL={#Url}
AppUpdatesURL={#Url}/releases
VersionInfoVersion={#Version}
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0.22000
DefaultDirName={autopf}\{#Name}
DisableProgramGroupPage=yes
WizardStyle=modern dynamic windows11
SetupIconFile=..\assets\icon\karfunkel.ico
UninstallDisplayIcon={app}\karfunkel.exe
OutputBaseFilename=karfunkel-{#Version}-setup
Compression=lzma2/max
SolidCompression=yes
LZMAUseSeparateProcess=yes
ChangesAssociations=yes
; Open windows are closed. They save their position.
CloseApplications=yes
RestartApplications=no
; Stopped halfway, an update would leave files of two versions.
AllowCancelDuringInstall=no
; The first time that of Windows, or English. Later the same as before.
ShowLanguageDialog=no

[Languages]
Name: en; MessagesFile: "compiler:Default.isl"
Name: de; MessagesFile: "compiler:Languages\German.isl"

[CustomMessages]
en.MediaFile=Media file
de.MediaFile=Mediendatei
en.About=A small video player
de.About=Ein kleiner Videoplayer
en.StillConverting={#Name} is still converting a file. Run this setup again when it is done.
de.StillConverting={#Name} konvertiert noch eine Datei. Bitte das Setup danach noch einmal starten.
en.CloseWindows=Close all windows of {#Name} first.
de.CloseWindows=Bitte zuerst alle Fenster von {#Name} schließen.

[Tasks]
Name: desktopicon; Description: "{cm:CreateDesktopIcon}"; Flags: unchecked

[InstallDelete]
; What an older version brought along may be gone from this one.
Type: filesandordirs; Name: "{app}\shaders"
Type: filesandordirs; Name: "{app}\licenses"

[Files]
Source: "{#Stage}\*"; Excludes: "\karfunkel.exe"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs
; Last, so that an update that fails halfway still counts as the old version and can be repeated.
Source: "{#Stage}\karfunkel.exe"; DestDir: "{app}"; Flags: ignoreversion

[UninstallDelete]
; Caches, the network that understands speech, and the subtitles made with it. The settings and the positions to resume at stay.
Type: filesandordirs; Name: "{localappdata}\{#Name}\intros"
Type: filesandordirs; Name: "{localappdata}\{#Name}\recent"
Type: filesandordirs; Name: "{localappdata}\{#Name}\rife"
Type: filesandordirs; Name: "{localappdata}\{#Name}\shaders"
Type: filesandordirs; Name: "{localappdata}\{#Name}\speech"
Type: filesandordirs; Name: "{localappdata}\{#Name}\subtitles"
Type: dirifempty; Name: "{localappdata}\{#Name}"

[Icons]
Name: "{autoprograms}\{#Name}"; Filename: "{app}\karfunkel.exe"
Name: "{autodesktop}\{#Name}"; Filename: "{app}\karfunkel.exe"; Tasks: desktopicon

[Registry]
; "Open with", and the list of programs in Settings > Apps > Default apps.
Root: HKCU; Subkey: "Software\Classes\{#Name}.Media"; ValueType: string; ValueData: "{cm:MediaFile}"; Flags: uninsdeletekey
Root: HKCU; Subkey: "Software\Classes\{#Name}.Media\DefaultIcon"; ValueType: string; ValueData: """{app}\karfunkel.exe"",0"
Root: HKCU; Subkey: "Software\Classes\{#Name}.Media\shell\open\command"; ValueType: string; ValueData: """{app}\karfunkel.exe"" ""%1"""
Root: HKCU; Subkey: "Software\{#Name}"; Flags: uninsdeletekey
Root: HKCU; Subkey: "Software\{#Name}\Capabilities"; ValueType: string; ValueName: "ApplicationName"; ValueData: "{#Name}"
Root: HKCU; Subkey: "Software\{#Name}\Capabilities"; ValueType: string; ValueName: "ApplicationDescription"; ValueData: "{cm:About}"
Root: HKCU; Subkey: "Software\RegisteredApplications"; ValueType: string; ValueName: "{#Name}"; ValueData: "Software\{#Name}\Capabilities"; Flags: uninsdeletevalue
#define Rest Types + " "
#define Type
#sub RegisterType
  #expr Type = Copy(Rest, 1, Pos(" ", Rest) - 1)
  #expr Rest = Copy(Rest, Pos(" ", Rest) + 1)
Root: HKCU; Subkey: "Software\Classes\.{#Type}"; Flags: uninsdeletekeyifempty
Root: HKCU; Subkey: "Software\Classes\.{#Type}\OpenWithProgids"; ValueType: string; ValueName: "{#Name}.Media"; ValueData: ""; Flags: uninsdeletevalue uninsdeletekeyifempty
Root: HKCU; Subkey: "Software\{#Name}\Capabilities\FileAssociations"; ValueType: string; ValueName: ".{#Type}"; ValueData: "{#Name}.Media"
#endsub
#for {0; Len(Rest) > 0; 0} RegisterType

[Run]
Filename: "{app}\karfunkel.exe"; Description: "{cm:LaunchProgram,{#Name}}"; Flags: nowait postinstall skipifsilent
; After an update. /VERYSILENT is for scripts, which want no window.
Filename: "{app}\karfunkel.exe"; Flags: nowait skipifnotsilent; Check: not VerySilent

[Code]
var
  Update: Boolean;

function InitializeSetup: Boolean;
var
  Folder: String;
begin
  Update := RegQueryStringValue(HKCU, 'Software\Microsoft\Windows\CurrentVersion\Uninstall\{#Name}_is1', 'Inno Setup: App Path', Folder)
    and FileExists(AddBackslash(Folder) + 'unins000.exe');
  // Named by the program, as is the one below.
  Result := not CheckForMutexes('Local\Karfunkel is converting');
  if not Result then
    SuppressibleMsgBox(CustomMessage('StillConverting'), mbError, MB_OK, IDOK);
end;

function InitializeUninstall: Boolean;
begin
  Result := True;
  while Result and CheckForMutexes('Local\Karfunkel is running') do
    Result := SuppressibleMsgBox(CustomMessage('CloseWindows'), mbError, MB_RETRYCANCEL, IDCANCEL) = IDRETRY;
end;

function ShouldSkipPage(PageID: Integer): Boolean;
begin
  Result := Update and (PageID <> wpFinished);
end;

function VerySilent: Boolean;
begin
  Result := Pos('/VERYSILENT', Uppercase(GetCmdTail)) > 0;
end;

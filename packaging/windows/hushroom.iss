; Hushroom's Windows installer. scripts/package-windows.py compiles it with
; Inno Setup 7 under Wine, from the same files as the portable ZIP.
;
; It installs for the person running it, without administrator rights, and can
; start Hushroom in the tray when they sign in. That is the Run key value
; Settings > Advanced > "Start when you sign in" writes (src/autostart.rs), so
; the installer and the setting turn the same thing on and off.

#ifndef AppVersion
  #error Compile through scripts/package-windows.py, which defines AppVersion, VersionNumber and SourceDir
#endif
; The full preview defines Edition and FileSuffix; the Discord release neither.
; Both share the AppId, so installing one replaces the other.
#ifdef Edition
  #define DisplayName "Hushroom (" + Edition + ")"
#else
  #define DisplayName "Hushroom"
  #define FileSuffix ""
#endif

[Setup]
; Windows knows an installed Hushroom by this; never change it.
AppId={{9586A547-1C5D-49CC-A661-81D699CC1B73}
AppName=Hushroom
AppVersion={#AppVersion}
AppVerName={#DisplayName} {#AppVersion}
AppPublisher=HiveTalk
AppPublisherURL=https://github.com/HiveTalk/hushroom
AppSupportURL=https://github.com/HiveTalk/hushroom/issues
AppUpdatesURL=https://github.com/HiveTalk/hushroom/releases
VersionInfoVersion={#VersionNumber}
; Per user: %LOCALAPPDATA%\Programs\Hushroom, with no UAC prompt.
PrivilegesRequired=lowest
DefaultDirName={autopf}\Hushroom
DisableProgramGroupPage=yes
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0
OutputBaseFilename=Hushroom-{#AppVersion}{#FileSuffix}-windows-x64-setup
SetupIconFile=hushroom.ico
UninstallDisplayIcon={app}\hushroom.exe
UninstallDisplayName={#DisplayName}
WizardStyle=modern
Compression=lzma2/max
SolidCompression=yes
; Hushroom keeps running in the tray with its window closed, so an update or
; uninstall closes it rather than asking.
CloseApplications=force
RestartApplications=no
#ifdef LicenseFile
LicenseFile={#LicenseFile}
#endif

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[CustomMessages]
english.StartOnSignIn=Start Hushroom automatically when Windows starts
english.StartOnSignInGroup=Startup:

[Tasks]
Name: "startonsignin"; Description: "{cm:StartOnSignIn}"; GroupDescription: "{cm:StartOnSignInGroup}"
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked

[Files]
; README.txt explains the ZIP; the installer needs no instructions.
Source: "{#SourceDir}\*"; Excludes: "README.txt"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs createallsubdirs

[Icons]
Name: "{autoprograms}\Hushroom"; Filename: "{app}\hushroom.exe"
Name: "{autodesktop}\Hushroom"; Filename: "{app}\hushroom.exe"; Tasks: desktopicon

[Registry]
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueType: string; ValueName: "Hushroom"; ValueData: """{app}\hushroom.exe"" --background"; Tasks: startonsignin
; Chosen here, it starts even if Task Manager had turned it off before.
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run"; ValueType: none; ValueName: "Hushroom"; Flags: deletevalue dontcreatekey; Tasks: startonsignin
; Hushroom's own links open here; claiming Discord's stays the person's choice.
Root: HKCU; Subkey: "Software\Classes\hushroom"; ValueType: string; ValueName: ""; ValueData: "URL:Hushroom Protocol"; Flags: uninsdeletekey
Root: HKCU; Subkey: "Software\Classes\hushroom"; ValueType: string; ValueName: "URL Protocol"; ValueData: ""; Flags: uninsdeletekey
Root: HKCU; Subkey: "Software\Classes\hushroom\DefaultIcon"; ValueType: string; ValueName: ""; ValueData: """{app}\hushroom.exe"",0"; Flags: uninsdeletekey
Root: HKCU; Subkey: "Software\Classes\hushroom\shell\open\command"; ValueType: string; ValueName: ""; ValueData: """{app}\hushroom.exe"" --open-link ""%1"""; Flags: uninsdeletekey
; Settings keeps the app discord:// links opened before claiming them here;
; uninstalling gives them back (below) and drops what was kept.
Root: HKCU; Subkey: "Software\Hushroom"; Flags: uninsdeletekeyifempty dontcreatekey
Root: HKCU; Subkey: "Software\Hushroom\DiscordProtocol"; Flags: uninsdeletekey dontcreatekey
; Each start registers Hushroom's name and icon for its notifications
; (src/notify.rs); uninstalling forgets them.
Root: HKCU; Subkey: "Software\Classes\AppUserModelId\org.hivetalk.Hushroom"; Flags: uninsdeletekey dontcreatekey
; Uninstalling stops starting at sign-in, however it was turned on.
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueType: none; ValueName: "Hushroom"; Flags: uninsdeletevalue dontcreatekey
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run"; ValueType: none; ValueName: "Hushroom"; Flags: uninsdeletevalue dontcreatekey

[Run]
Filename: "{app}\hushroom.exe"; Description: "{cm:LaunchProgram,Hushroom}"; Flags: nowait postinstall skipifsilent

[UninstallRun]
; Before the files go: discord:// links open in the app that had them again,
; if Settings claimed them for this Hushroom.
Filename: "{app}\hushroom.exe"; Parameters: "--release-discord-links"; Flags: runhidden waituntilterminated; RunOnceId: "ReleaseDiscordLinks"

; audio-swapper のインストーラー（Inno Setup 6）。
; scripts/package.ps1 から、版（AppVersion）・実行ファイルのあるフォルダ（SourceDir）・
; 出力先（OutputDir）を /D で渡してコンパイルする。
;
; 管理者権限なしで、利用者ごとに %LOCALAPPDATA%\Programs へインストールする。
; アンインストール時は、ダウンロードした外部ツールとキャッシュ（%LOCALAPPDATA%\audio-swapper）
; も消す。一時フォルダの作った動画は、OS の掃除に任せて残す。

#ifndef AppVersion
  #error AppVersion を /DAppVersion=x.y.z で指定してください
#endif
#ifndef SourceDir
  #error SourceDir を /DSourceDir=<実行ファイルのあるフォルダ> で指定してください
#endif
#ifndef OutputDir
  #define OutputDir "."
#endif

#define AppName "audio-swapper"
#define AppExe "audio-swapper.exe"

[Setup]
; AppId は版をまたいで変えない（上書きインストールとアンインストールの識別に使う）
AppId={{D42C8DE9-EF6A-4479-B169-F2F25D05FCDD}
AppName={#AppName}
AppVersion={#AppVersion}
AppVerName={#AppName} {#AppVersion}
AppPublisher=SpiderAircrafts
AppPublisherURL=https://github.com/SpiderAircrafts/audio-swapper
AppSupportURL=https://github.com/SpiderAircrafts/audio-swapper/issues
AppUpdatesURL=https://github.com/SpiderAircrafts/audio-swapper/releases
PrivilegesRequired=lowest
DefaultDirName={autopf}\{#AppName}
DisableProgramGroupPage=yes
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0
LicenseFile=..\..\LICENSE
UninstallDisplayIcon={app}\{#AppExe}
UninstallDisplayName={#AppName}
OutputDir={#OutputDir}
OutputBaseFilename={#AppName}-{#AppVersion}-setup
Compression=lzma2/max
SolidCompression=yes
WizardStyle=modern
; 実行中のアプリを閉じてから上書き・アンインストールする
CloseApplications=yes

[Languages]
Name: "japanese"; MessagesFile: "compiler:Languages\Japanese.isl"
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked

[Files]
Source: "{#SourceDir}\{#AppExe}"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\LICENSE"; DestDir: "{app}"; DestName: "LICENSE.txt"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\{#AppName}"; Filename: "{app}\{#AppExe}"
Name: "{autodesktop}\{#AppName}"; Filename: "{app}\{#AppExe}"; Tasks: desktopicon

[Run]
Filename: "{app}\{#AppExe}"; Description: "{cm:LaunchProgram,{#AppName}}"; Flags: nowait postinstall skipifsilent

[UninstallDelete]
; 初回起動時にダウンロードした外部ツール（bin）と、yt-dlp・deno のキャッシュ（cache）
Type: filesandordirs; Name: "{localappdata}\{#AppName}"

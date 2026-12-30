; SPDX-License-Identifier: GPL-2.0-or-later
; Script de Inno Setup para el instalador de Videodrome (Windows x64).
; Por defecto instala en modo por usuario (%LOCALAPPDATA%\Programs\Videodrome)
; sin requerir elevación UAC, permitiendo elegir instalación para todo el equipo.

#ifndef AppVersion
  #define AppVersion "0.5.3"
#endif

#ifndef SourceDir
  #define SourceDir "..\..\dist\Videodrome-Server-Windows"
#endif

#ifndef OutputDir
  #define OutputDir "..\..\dist"
#endif

[Setup]
AppId={{8E3C6B4A-5A9D-4F2E-9D1C-7B2E4F1A8C30}
AppName=Videodrome
AppVersion={#AppVersion}
AppVerName=Videodrome {#AppVersion}
AppPublisher=Videodrome
AppPublisherURL=https://videodrome.es/
AppSupportURL=https://github.com/caraveliko/Videodrome
AppUpdatesURL=https://github.com/caraveliko/Videodrome/releases
DefaultDirName={autopf}\Videodrome
DefaultGroupName=Videodrome
AllowNoIcons=yes
LicenseFile=..\..\LICENSE
InfoBeforeFile=DISCLAIMER.rtf
OutputDir={#OutputDir}
OutputBaseFilename=Videodrome-Setup-{#AppVersion}-x64
SetupIconFile=..\..\crates\mule-daemon\assets\app_icon.ico
WizardImageFile=assets\wizard-sidebar.bmp
WizardSmallImageFile=assets\wizard-header.bmp
WizardImageStretch=no
UninstallDisplayIcon={app}\mule-daemon.exe
UninstallDisplayName=Videodrome {#AppVersion}
PrivilegesRequired=lowest
PrivilegesRequiredOverridesAllowed=dialog
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
Compression=lzma2
SolidCompression=yes
WizardStyle=modern
DisableWelcomePage=no
ChangesEnvironment=yes
DisableProgramGroupPage=yes

[Languages]
Name: "spanish"; MessagesFile: "compiler:Languages\Spanish.isl"

[Messages]
WelcomeLabel2=Este asistente instalará [name/ver] en su equipo.%n%nVideodrome combina un motor P2P moderno (eD2K, Kad y BitTorrent) con interfaz web integrada y automatización multimedia.%n%nSe recomienda cerrar las demás aplicaciones antes de continuar.
InfoBeforeLabel=Exención de responsabilidad legal y términos de uso
InfoBeforeClickLabel=Por favor, lea atentamente el siguiente aviso y marque la casilla inferior para continuar.
FinishedLabel=La instalación de [name] se ha completado correctamente.%n%nLa interfaz web estará disponible en http://127.0.0.1:4660/ cuando el servicio esté en ejecución.

[Tasks]
Name: "desktopicon"; Description: "Crear acceso directo en el Escritorio (Videodrome)"; GroupDescription: "Accesos directos e integración:"
Name: "desktopwebui"; Description: "Crear acceso directo en el Escritorio a la interfaz web (WebUI)"; GroupDescription: "Accesos directos e integración:"; Flags: unchecked
Name: "urlhandlers"; Description: "Asociar enlaces ed2k:// con Videodrome"; GroupDescription: "Accesos directos e integración:"
Name: "autostart"; Description: "Iniciar Videodrome automáticamente al arrancar Windows"; GroupDescription: "Sistema y red:"
Name: "addtopath"; Description: "Añadir mule-cli al PATH"; GroupDescription: "Sistema y red:"
Name: "firewallrule"; Description: "Permitir Videodrome en el Firewall de Windows (puertos P2P)"; GroupDescription: "Sistema y red:"; Check: IsAdminInstallMode
Name: "defenderexcl"; Description: "Excluir la carpeta de descargas en Windows Defender"; GroupDescription: "Sistema y red:"; Flags: unchecked; Check: IsAdminInstallMode
Name: "downloadffmpeg"; Description: "Descargar e instalar ffmpeg y ffprobe (~85 MB, recomendado para audio/vídeo)"; GroupDescription: "Sistema y red:"; Check: ShouldOfferFfmpegDownload
Name: "installvcredist"; Description: "Descargar e instalar Microsoft Visual C++ Redistributable (x64)"; GroupDescription: "Sistema y red:"; Check: ShouldOfferVcRedist

[Files]
; Empaqueta los binarios y metadatos previamente ensamblados por build_windows_server.ps1
; (sin portable.flag para conservar configuración y base de datos en %LOCALAPPDATA%\eMuleRust).
Source: "{#SourceDir}\*"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs createallsubdirs
Source: "assets\web-icon.bmp"; Flags: dontcopy
Source: "assets\github-icon.bmp"; Flags: dontcopy

[Icons]
Name: "{group}\Videodrome"; Filename: "{app}\mule-daemon.exe"; IconFilename: "{app}\mule-daemon.exe"
Name: "{group}\Abrir interfaz web (WebUI)"; Filename: "http://127.0.0.1:4660/"
Name: "{group}\Web oficial de Videodrome"; Filename: "https://videodrome.es/"
Name: "{group}\Repositorio en GitHub"; Filename: "https://github.com/caraveliko/Videodrome"
Name: "{group}\Desinstalar Videodrome"; Filename: "{uninstallexe}"
Name: "{autodesktop}\Videodrome"; Filename: "{app}\mule-daemon.exe"; IconFilename: "{app}\mule-daemon.exe"; Tasks: desktopicon
Name: "{autodesktop}\Videodrome WebUI"; Filename: "http://127.0.0.1:4660/"; IconFilename: "{app}\mule-daemon.exe"; Tasks: desktopwebui

[Registry]
; Arranque automático en HKA (HKCU en modo por usuario, HKLM en modo administrador).
Root: HKA; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueType: string; ValueName: "Videodrome"; ValueData: """{app}\mule-daemon.exe"""; Flags: uninsdeletevalue; Tasks: autostart
; Asociación del protocolo ed2k:// mediante mule-cli.exe.
Root: HKA; Subkey: "Software\Classes\ed2k"; ValueType: string; ValueName: ""; ValueData: "URL:Protocolo eD2K (Videodrome)"; Flags: uninsdeletekey; Tasks: urlhandlers
Root: HKA; Subkey: "Software\Classes\ed2k"; ValueType: string; ValueName: "URL Protocol"; ValueData: ""; Tasks: urlhandlers
Root: HKA; Subkey: "Software\Classes\ed2k\DefaultIcon"; ValueType: string; ValueName: ""; ValueData: """{app}\mule-daemon.exe"",0"; Tasks: urlhandlers
Root: HKA; Subkey: "Software\Classes\ed2k\shell\open\command"; ValueType: string; ValueName: ""; ValueData: """{app}\mule-cli.exe"" downloads add ""%1"""; Tasks: urlhandlers

[Run]
Filename: "{app}\mule-daemon.exe"; Description: "{cm:LaunchProgram,Videodrome}"; Flags: nowait postinstall skipifsilent
Filename: "powershell.exe"; Parameters: "-NoProfile -ExecutionPolicy Bypass -WindowStyle Hidden -Command ""for ($i=0; $i -lt 16; $i++) {{ try {{ $c = New-Object Net.Sockets.TcpClient('127.0.0.1', 4660); $c.Close(); break }} catch {{ Start-Sleep -Milliseconds 500 }} }}; Start-Process 'http://127.0.0.1:4660/'"""; Description: "Abrir la interfaz web de Videodrome (http://127.0.0.1:4660/)"; Flags: nowait postinstall skipifsilent unchecked

[Code]
var
  DownloadsDirPage: TInputDirWizardPage;
  StorageModePage: TInputOptionWizardPage;
  NfsPathPage: TInputQueryWizardPage;
  DownloadPage: TDownloadWizardPage;
  FfmpegZipReady: Boolean;
  VcRedistReady: Boolean;
  DisclaimerAcceptCheck: TNewCheckBox;
  TaskHintLabel: TNewStaticText;
  TaskHoverTimerActive: Boolean;
  LastTaskHintIdx: Integer;

function GetCursorPos(var lpPoint: TPoint): BOOL;
  external 'GetCursorPos@user32.dll stdcall';
function ScreenToClient(hWnd: HWND; var lpPoint: TPoint): BOOL;
  external 'ScreenToClient@user32.dll stdcall';
function SetTimer(hWnd: HWND; nIDEvent, uElapse: LongWord; lpTimerFunc: LongWord): LongWord;
  external 'SetTimer@user32.dll stdcall';
function KillTimer(hWnd: HWND; uIDEvent: LongWord): BOOL;
  external 'KillTimer@user32.dll stdcall';

procedure OpenExternalUrl(const Url: string);
var
  ErrCode: Integer;
begin
  ShellExec('open', Url, '', '', SW_SHOWNORMAL, ewNoWait, ErrCode);
end;

procedure WebLinkClick(Sender: TObject);
begin
  OpenExternalUrl('https://videodrome.es/');
end;

procedure GitHubLinkClick(Sender: TObject);
begin
  OpenExternalUrl('https://github.com/caraveliko/Videodrome');
end;

procedure DisclaimerCheckClick(Sender: TObject);
begin
  if WizardForm.CurPageID = wpInfoBefore then
    WizardForm.NextButton.Enabled := DisclaimerAcceptCheck.Checked;
end;

procedure CreateBottomBarLinks();
var
  WebIcon: TBitmapImage;
  GitHubIcon: TBitmapImage;
  BaseTop: Integer;
begin
  ExtractTemporaryFile('web-icon.bmp');
  ExtractTemporaryFile('github-icon.bmp');
  BaseTop := WizardForm.NextButton.Top - ScaleY(1);

  WebIcon := TBitmapImage.Create(WizardForm);
  WebIcon.Parent := WizardForm;
  WebIcon.Bitmap.LoadFromFile(ExpandConstant('{tmp}\web-icon.bmp'));
  WebIcon.AutoSize := True;
  WebIcon.Left := ScaleX(16);
  WebIcon.Top := BaseTop;
  WebIcon.Cursor := crHand;
  WebIcon.Hint := 'Abrir web oficial (https://videodrome.es/)';
  WebIcon.ShowHint := True;
  WebIcon.OnClick := @WebLinkClick;

  GitHubIcon := TBitmapImage.Create(WizardForm);
  GitHubIcon.Parent := WizardForm;
  GitHubIcon.Bitmap.LoadFromFile(ExpandConstant('{tmp}\github-icon.bmp'));
  GitHubIcon.AutoSize := True;
  GitHubIcon.Left := WebIcon.Left + WebIcon.Width + ScaleX(8);
  GitHubIcon.Top := BaseTop;
  GitHubIcon.Cursor := crHand;
  GitHubIcon.Hint := 'Abrir repositorio en GitHub (https://github.com/caraveliko/Videodrome)';
  GitHubIcon.ShowHint := True;
  GitHubIcon.OnClick := @GitHubLinkClick;
end;

procedure UpdateTaskHintAtCursor(hWnd: HWND; uMsg, idEvent, dwTime: LongWord);
var
  Pt: TPoint;
  MsgRes: Longint;
  Idx: Integer;
  Cap: string;
  Desc: string;
begin
  if WizardForm.CurPageID <> wpSelectTasks then
    Exit;
  if not GetCursorPos(Pt) then
    Exit;
  if not ScreenToClient(WizardForm.TasksList.Handle, Pt) then
    Exit;

  if (Pt.X < 0) or (Pt.Y < 0) or (Pt.X >= WizardForm.TasksList.Width) or (Pt.Y >= WizardForm.TasksList.Height) then
    Idx := -1
  else
  begin
    MsgRes := SendMessage(WizardForm.TasksList.Handle, $01A9, 0, (Pt.Y shl 16) or (Pt.X and $FFFF));
    if (MsgRes shr 16) <> 0 then
      Idx := -1
    else
      Idx := MsgRes and $FFFF;
  end;

  if (Idx < 0) or (Idx >= WizardForm.TasksList.Items.Count) then
    Idx := -1;

  if Idx = LastTaskHintIdx then
    Exit;
  LastTaskHintIdx := Idx;

  Desc := '';
  if Idx >= 0 then
  begin
    Cap := WizardForm.TasksList.ItemCaption[Idx];
    if Pos('PATH', Cap) > 0 then
      Desc := 'Permite ejecutar "mule-cli" desde cualquier terminal (CMD o PowerShell) sin escribir la ruta completa.'
    else if Pos('ed2k://', Cap) > 0 then
      Desc := 'Envía automáticamente los enlaces ed2k:// del navegador a Videodrome mediante mule-cli.'
    else if Pos('WebUI', Cap) > 0 then
      Desc := 'Crea un acceso directo en el Escritorio para abrir la interfaz web (http://127.0.0.1:4660/).'
    else if Pos('Escritorio', Cap) > 0 then
      Desc := 'Crea un acceso directo en el Escritorio para iniciar Videodrome.'
    else if Pos('arrancar Windows', Cap) > 0 then
      Desc := 'Inicia Videodrome en segundo plano automáticamente al iniciar sesión en Windows.'
    else if Pos('Firewall', Cap) > 0 then
      Desc := 'Añade una regla de entrada para evitar bloqueos P2P (LowID) en el Firewall de Windows.'
    else if Pos('Defender', Cap) > 0 then
      Desc := 'Excluye las carpetas temporales y de descargas para evitar ralentizaciones al verificar hashes.'
    else if Pos('ffmpeg', Cap) > 0 then
      Desc := 'Descarga ffmpeg.exe y ffprobe.exe en {app}\tools\ffmpeg para habilitar transcodificación y sincronización VAD.'
    else if Pos('Visual C++', Cap) > 0 then
      Desc := 'Instala las bibliotecas de ejecución Visual C++ 2015-2022 (x64) requeridas en Windows.';
  end;

  WizardForm.TasksList.Hint := Desc;
  if Desc <> '' then
    TaskHintLabel.Caption := Desc
  else
    TaskHintLabel.Caption := 'Pasa el ratón sobre una opción para ver su descripción.';
end;

procedure CreateTaskHintSupport();
begin
  LastTaskHintIdx := -2;
  TaskHoverTimerActive := False;
  WizardForm.TasksList.Height := WizardForm.TasksList.Height - ScaleY(28);
  WizardForm.TasksList.ShowHint := True;

  TaskHintLabel := TNewStaticText.Create(WizardForm);
  TaskHintLabel.Parent := WizardForm.SelectTasksPage;
  TaskHintLabel.AutoSize := False;
  TaskHintLabel.WordWrap := True;
  TaskHintLabel.Font.Color := $00695547;
  TaskHintLabel.Left := WizardForm.TasksList.Left;
  TaskHintLabel.Top := WizardForm.TasksList.Top + WizardForm.TasksList.Height + ScaleY(6);
  TaskHintLabel.Width := WizardForm.TasksList.Width;
  TaskHintLabel.Height := ScaleY(26);
  TaskHintLabel.Caption := 'Pasa el ratón sobre una opción para ver su descripción.';
end;

procedure CreateDisclaimerCheckbox();
begin
  WizardForm.InfoBeforeMemo.Height := WizardForm.InfoBeforeMemo.Height - ScaleY(28);

  DisclaimerAcceptCheck := TNewCheckBox.Create(WizardForm);
  DisclaimerAcceptCheck.Parent := WizardForm.InfoBeforePage;
  DisclaimerAcceptCheck.Caption := 'He leído y acepto la exención de responsabilidad legal y los términos de uso';
  DisclaimerAcceptCheck.Font.Style := [fsBold];
  DisclaimerAcceptCheck.Left := WizardForm.InfoBeforeMemo.Left;
  DisclaimerAcceptCheck.Top := WizardForm.InfoBeforeMemo.Top + WizardForm.InfoBeforeMemo.Height + ScaleY(8);
  DisclaimerAcceptCheck.Width := WizardForm.InfoBeforeMemo.Width;
  DisclaimerAcceptCheck.Height := ScaleY(20);
  DisclaimerAcceptCheck.Checked := False;
  DisclaimerAcceptCheck.OnClick := @DisclaimerCheckClick;
end;

function EscapeJsonString(const S: string): string;
var
  I: Integer;
  Ch: Char;
begin
  Result := '';
  for I := 1 to Length(S) do
  begin
    Ch := S[I];
    if Ch = '\' then
      Result := Result + '\\'
    else if Ch = '"' then
      Result := Result + '\"'
    else
      Result := Result + Ch;
  end;
end;

function OnDownloadProgress(const Url, FileName: string; const Progress, ProgressMax: Int64): Boolean;
begin
  if Progress = ProgressMax then
    Log(Format('Descarga de %s completada.', [FileName]));
  Result := True;
end;

procedure InitializeWizard();
begin
  CreateBottomBarLinks();
  CreateDisclaimerCheckbox();
  CreateTaskHintSupport();

  FfmpegZipReady := False;
  VcRedistReady := False;
  DownloadPage := CreateDownloadPage(
    SetupMessage(msgWizardPreparing),
    SetupMessage(msgPreparingDesc),
    @OnDownloadProgress
  );

  DownloadsDirPage := CreateInputDirPage(
    wpSelectTasks,
    'Carpeta de descargas y biblioteca',
    '¿Dónde deseas guardar tus archivos descargados?',
    'Selecciona la carpeta principal donde Videodrome almacenará los vídeos descargados.',
    False,
    ''
  );
  DownloadsDirPage.Add('');
  DownloadsDirPage.Values[0] := ExpandConstant('{userdocs}\Videodrome');

  StorageModePage := CreateInputOptionPage(
    DownloadsDirPage.ID,
    'Modo de almacenamiento',
    'Elige cómo gestionará Videodrome tu biblioteca multimedia',
    'Puedes trabajar en modo local o conectar una ruta de red/NAS (NFS).',
    True,
    False
  );
  StorageModePage.Add('Modo Simple (Local) — Guardar descargas y biblioteca en este equipo');
  StorageModePage.Add('Modo Red / NAS (NFS) — Guardar la biblioteca en un recurso de red o montaje NFS');
  StorageModePage.SelectedValueIndex := 0;

  NfsPathPage := CreateInputQueryPage(
    StorageModePage.ID,
    'Configuración de red / NAS (NFS)',
    'Indica la ruta de destino en tu NAS o montaje NFS',
    'Introduce la ruta de montaje o recurso compartido de red donde se organizarán los vídeos (p. ej. Z:\Media o \\nas\video).'
  );
  NfsPathPage.Add('Ruta de montaje o recurso NFS:', False);
end;

function IsExistingInstallation(): Boolean;
begin
  Result := FileExists(ExpandConstant('{localappdata}\eMuleRust\mule.db'));
end;

function HasFfmpegAvailable(): Boolean;
begin
  Result :=
    FileExists(ExpandConstant('{app}\tools\ffmpeg\ffmpeg.exe')) or
    (FileSearch('ffmpeg.exe', GetEnv('PATH')) <> '');
end;

function ShouldOfferFfmpegDownload(): Boolean;
begin
  Result := not HasFfmpegAvailable();
end;

function IsVcRedistInstalled(): Boolean;
var
  InstalledVal: Cardinal;
begin
  Result :=
    (RegQueryDWordValue(HKLM, 'SOFTWARE\Microsoft\VisualStudio\14.0\VC\Runtimes\x64', 'Installed', InstalledVal) and (InstalledVal = 1)) or
    FileExists(ExpandConstant('{sys}\vcruntime140.dll'));
end;

function ShouldOfferVcRedist(): Boolean;
begin
  Result := not IsVcRedistInstalled();
end;

procedure InstallDownloadedVcRedist();
var
  ExePath: string;
  ResultCode: Integer;
begin
  if not VcRedistReady then
    Exit;
  ExePath := ExpandConstant('{tmp}\vc_redist.x64.exe');
  if FileExists(ExePath) then
    Exec(ExePath, '/install /quiet /norestart', '', SW_HIDE, ewWaitUntilTerminated, ResultCode);
end;

procedure ExtractDownloadedFfmpeg();
var
  ZipPath: string;
  ExtractDir: string;
  DestDir: string;
  PsCmd: string;
  ResultCode: Integer;
begin
  if not FfmpegZipReady then
    Exit;
  ZipPath := ExpandConstant('{tmp}\ffmpeg-release-essentials.zip');
  if not FileExists(ZipPath) then
    Exit;
  ExtractDir := ExpandConstant('{tmp}\ffmpeg_extract');
  DestDir := ExpandConstant('{app}\tools\ffmpeg');
  ForceDirectories(DestDir);

  PsCmd :=
    '-NoProfile -ExecutionPolicy Bypass -Command "' +
    'Expand-Archive -LiteralPath ''' + ZipPath + ''' -DestinationPath ''' + ExtractDir + ''' -Force; ' +
    'Get-ChildItem -Path ''' + ExtractDir + ''' -Include ffmpeg.exe,ffprobe.exe -Recurse -File | ' +
    'ForEach-Object { Copy-Item -LiteralPath $_.FullName -Destination (Join-Path ''' + DestDir + ''' $_.Name) -Force }; ' +
    'Remove-Item -LiteralPath ''' + ExtractDir + ''' -Recurse -Force -ErrorAction SilentlyContinue"';
  Exec('powershell.exe', PsCmd, '', SW_HIDE, ewWaitUntilTerminated, ResultCode);
end;

function ShouldSkipPage(PageID: Integer): Boolean;
begin
  Result := False;
  if (PageID = DownloadsDirPage.ID) or (PageID = StorageModePage.ID) then
    Result := IsExistingInstallation()
  else if PageID = NfsPathPage.ID then
    Result := IsExistingInstallation() or (StorageModePage.SelectedValueIndex = 0);
end;

function TestDirWritable(const DirPath: string): Boolean;
var
  ProbeFile: string;
begin
  Result := False;
  if not ForceDirectories(DirPath) then
    Exit;
  ProbeFile := AddBackslash(DirPath) + '.videodrome_write_test.tmp';
  if SaveStringToFile(ProbeFile, 'ok', False) then
  begin
    DeleteFile(ProbeFile);
    Result := True;
  end;
end;

function FormatFreeSpaceGb(const DirPath: string): string;
var
  FreeMb, TotalMb: Cardinal;
begin
  Result := '';
  if GetSpaceOnDisk(DirPath, True, FreeMb, TotalMb) then
    Result := Format('%d,%d GB libres', [FreeMb div 1024, ((FreeMb mod 1024) * 10) div 1024]);
end;

function DetectBusyPortsWarning(): string;
var
  OutFile: string;
  Content: AnsiString;
  TextStr: string;
  ResultCode: Integer;
  BusyList: string;
begin
  Result := '';
  OutFile := ExpandConstant('{tmp}\vd_ports.txt');
  if not Exec('cmd.exe', '/C netstat -ano > "' + OutFile + '"', '', SW_HIDE, ewWaitUntilTerminated, ResultCode) then
    Exit;
  if not LoadStringFromFile(OutFile, Content) then
    Exit;
  TextStr := string(Content);
  BusyList := '';
  if Pos(':4660 ', TextStr) > 0 then
    BusyList := BusyList + '4660 (WebUI), ';
  if Pos(':39735 ', TextStr) > 0 then
    BusyList := BusyList + '39735 (eD2K), ';
  if Pos(':39737 ', TextStr) > 0 then
    BusyList := BusyList + '39737 (Kad), ';
  if BusyList <> '' then
  begin
    Delete(BusyList, Length(BusyList) - 1, 2);
    Result := BusyList;
  end;
end;

function NextButtonClick(CurPageID: Integer): Boolean;
var
  DlDir: string;
begin
  Result := True;
  if CurPageID = wpInfoBefore then
  begin
    if not DisclaimerAcceptCheck.Checked then
    begin
      MsgBox('Debes leer y aceptar la exención de responsabilidad legal para continuar con la instalación.', mbError, MB_OK);
      Result := False;
    end;
  end
  else if CurPageID = DownloadsDirPage.ID then
  begin
    DlDir := Trim(DownloadsDirPage.Values[0]);
    if DlDir = '' then
    begin
      MsgBox('Por favor, selecciona una carpeta de descargas válida.', mbError, MB_OK);
      Result := False;
    end
    else if not TestDirWritable(DlDir) then
    begin
      MsgBox(
        'No se tienen permisos de escritura en la carpeta seleccionada:' + #13#10 + DlDir + #13#10 +
        'Elige otra carpeta o ejecuta el instalador como administrador.',
        mbError,
        MB_OK
      );
      Result := False;
    end;
  end
  else if CurPageID = NfsPathPage.ID then
  begin
    if (StorageModePage.SelectedValueIndex = 1) and (Trim(NfsPathPage.Values[0]) = '') then
    begin
      MsgBox('Por favor, introduce la ruta de montaje o recurso de red NFS.', mbError, MB_OK);
      Result := False;
    end;
  end
  else if CurPageID = wpReady then
  begin
    FfmpegZipReady := False;
    VcRedistReady := False;
    if ((not HasFfmpegAvailable()) and WizardIsTaskSelected('downloadffmpeg')) or
       ((not IsVcRedistInstalled()) and WizardIsTaskSelected('installvcredist')) then
    begin
      DownloadPage.Clear;
      if (not HasFfmpegAvailable()) and WizardIsTaskSelected('downloadffmpeg') then
        DownloadPage.Add('https://www.gyan.dev/ffmpeg/builds/ffmpeg-release-essentials.zip', 'ffmpeg-release-essentials.zip', '');
      if (not IsVcRedistInstalled()) and WizardIsTaskSelected('installvcredist') then
        DownloadPage.Add('https://aka.ms/vs/17/release/vc_redist.x64.exe', 'vc_redist.x64.exe', '');
      DownloadPage.Show;
      try
        try
          DownloadPage.Download;
          if (not HasFfmpegAvailable()) and WizardIsTaskSelected('downloadffmpeg') then
            FfmpegZipReady := True;
          if (not IsVcRedistInstalled()) and WizardIsTaskSelected('installvcredist') then
            VcRedistReady := True;
        except
          if not DownloadPage.AbortedByUser then
            MsgBox(
              'No se pudieron descargar los componentes adicionales (' + GetExceptionMessage + ').' + #13#10 +
              'La instalación de Videodrome continuará igualmente.',
              mbInformation,
              MB_OK
            );
        end;
      finally
        DownloadPage.Hide;
      end;
    end;
  end;
end;

procedure WriteInstallerSeed();
var
  DataDir: string;
  DbPath: string;
  SeedPath: string;
  DlDir: string;
  NasDir: string;
  IsNfs: string;
  JsonContent: string;
begin
  DataDir := ExpandConstant('{localappdata}\eMuleRust');
  DbPath := DataDir + '\mule.db';
  if FileExists(DbPath) then
    Exit;

  ForceDirectories(DataDir);
  DlDir := Trim(DownloadsDirPage.Values[0]);
  if StorageModePage.SelectedValueIndex = 1 then
  begin
    IsNfs := 'true';
    NasDir := Trim(NfsPathPage.Values[0]);
  end
  else
  begin
    IsNfs := 'false';
    NasDir := '';
  end;

  JsonContent :=
    '{' +
    '"defaultDownloadDirectory":"' + EscapeJsonString(DlDir) + '",' +
    '"nasRequireNfs":' + IsNfs + ',' +
    '"nasRootDir":"' + EscapeJsonString(NasDir) + '"' +
    '}';

  SeedPath := DataDir + '\installer_seed.json';
  SaveStringToFile(SeedPath, JsonContent, False);
end;

function UpdateReadyMemo(Space, NewLine, MemoUserInfoInfo, MemoDirInfo, MemoTypeInfo, MemoComponentsInfo, MemoGroupInfo, MemoTasksInfo: string): string;
var
  S: string;
  DlDir: string;
  FreeSpaceText: string;
  BusyPorts: string;
begin
  S := '';
  if MemoDirInfo <> '' then
    S := S + MemoDirInfo + NewLine + NewLine;
  if MemoTasksInfo <> '' then
    S := S + MemoTasksInfo + NewLine + NewLine;

  if IsExistingInstallation() then
  begin
    S := S + 'Configuración existente:' + NewLine +
      Space + 'Se conservarán tus descargas, biblioteca y ajustes previos.' + NewLine + NewLine;
  end
  else
  begin
    DlDir := Trim(DownloadsDirPage.Values[0]);
    FreeSpaceText := FormatFreeSpaceGb(DlDir);
    if FreeSpaceText <> '' then
      FreeSpaceText := ' (' + FreeSpaceText + ')';
    S := S + 'Carpeta de descargas y biblioteca:' + NewLine +
      Space + DlDir + FreeSpaceText + NewLine + NewLine;
    if StorageModePage.SelectedValueIndex = 1 then
      S := S + 'Modo de almacenamiento:' + NewLine +
        Space + 'Modo Red / NAS (NFS): ' + Trim(NfsPathPage.Values[0]) + NewLine + NewLine
    else
      S := S + 'Modo de almacenamiento:' + NewLine +
        Space + 'Modo Simple (Local)' + NewLine + NewLine;
  end;

  BusyPorts := DetectBusyPortsWarning();
  if BusyPorts <> '' then
    S := S + 'Aviso de puertos en uso:' + NewLine +
      Space + 'Detectados puertos activos (' + BusyPorts + '). Si pertenecen a otro programa, cierra el servicio conflictivo.' + NewLine + NewLine;

  if not HasFfmpegAvailable() and (not WizardIsTaskSelected('downloadffmpeg')) then
    S := S + 'Aviso opcional (multimedia):' + NewLine +
      Space + 'No se detectó ffmpeg.exe en el PATH; instálalo para habilitar transcodificación y sincronización de audio VAD.' + NewLine;

  Result := S;
end;

procedure ConfigureWindowsFirewallRule(InstallRule: Boolean);
var
  ResultCode: Integer;
  ExePath: string;
begin
  if not IsAdminInstallMode then
    Exit;
  Exec('netsh.exe', 'advfirewall firewall delete rule name="Videodrome P2P"', '', SW_HIDE, ewWaitUntilTerminated, ResultCode);
  if InstallRule then
  begin
    ExePath := ExpandConstant('{app}\mule-daemon.exe');
    Exec(
      'netsh.exe',
      'advfirewall firewall add rule name="Videodrome P2P" dir=in action=allow program="' + ExePath + '" enable=yes',
      '',
      SW_HIDE,
      ewWaitUntilTerminated,
      ResultCode
    );
  end;
end;

procedure ConfigureDefenderExclusion();
var
  ResultCode: Integer;
  DlDir: string;
  TempDir: string;
  PsCmd: string;
begin
  if not IsAdminInstallMode then
    Exit;
  DlDir := Trim(DownloadsDirPage.Values[0]);
  TempDir := ExpandConstant('{localappdata}\eMuleRust\temp');
  PsCmd := '-NoProfile -ExecutionPolicy Bypass -Command "Add-MpPreference -ExclusionPath ''' + TempDir + '''';
  if DlDir <> '' then
    PsCmd := PsCmd + ',''' + DlDir + '''';
  PsCmd := PsCmd + '"';
  Exec('powershell.exe', PsCmd, '', SW_HIDE, ewWaitUntilTerminated, ResultCode);
end;

// Detiene de forma ordenada las instancias en ejecución para liberar bloqueos de archivo.
procedure StopRunningDaemon();
var
  ResultCode: Integer;
begin
  Exec('taskkill.exe', '/IM mule-daemon.exe', '', SW_HIDE, ewWaitUntilTerminated, ResultCode);
  Sleep(800);
  Exec('taskkill.exe', '/IM mule-daemon.exe /F', '', SW_HIDE, ewWaitUntilTerminated, ResultCode);
  Exec('taskkill.exe', '/IM mule-assistant.exe /F', '', SW_HIDE, ewWaitUntilTerminated, ResultCode);
  Exec('taskkill.exe', '/IM mule-cli.exe /F', '', SW_HIDE, ewWaitUntilTerminated, ResultCode);
  Sleep(400);
end;

function GetEnvironmentRootKey(): Integer;
begin
  if IsAdminInstallMode then
    Result := HKEY_LOCAL_MACHINE
  else
    Result := HKEY_CURRENT_USER;
end;

function GetEnvironmentSubKey(): string;
begin
  if IsAdminInstallMode then
    Result := 'SYSTEM\CurrentControlSet\Control\Session Manager\Environment'
  else
    Result := 'Environment';
end;

// Añade una carpeta al PATH del usuario o del sistema evitando duplicados.
procedure EnvAddPath(PathToAdd: string);
var
  Paths: string;
  RootKey: Integer;
  SubKey: string;
begin
  RootKey := GetEnvironmentRootKey();
  SubKey := GetEnvironmentSubKey();

  if not RegQueryStringValue(RootKey, SubKey, 'Path', Paths) then
    Paths := '';

  if Pos(';' + Uppercase(PathToAdd) + ';', ';' + Uppercase(Paths) + ';') > 0 then
    Exit;

  if (Paths <> '') and (Paths[Length(Paths)] <> ';') then
    Paths := Paths + ';';
  Paths := Paths + PathToAdd;

  RegWriteExpandStringValue(RootKey, SubKey, 'Path', Paths);
end;

// Elimina la carpeta de la aplicación del PATH durante la desinstalación.
procedure EnvRemovePath(PathToRemove: string);
var
  Paths: string;
  RootKey: Integer;
  SubKey: string;
  P: Integer;
begin
  RootKey := GetEnvironmentRootKey();
  SubKey := GetEnvironmentSubKey();

  if not RegQueryStringValue(RootKey, SubKey, 'Path', Paths) then
    Exit;

  P := Pos(';' + Uppercase(PathToRemove) + ';', ';' + Uppercase(Paths) + ';');
  if P = 0 then
    Exit;

  // Normaliza con delimitadores para extraer exactamente el segmento coincidente.
  Paths := ';' + Paths + ';';
  Delete(Paths, P, Length(PathToRemove) + 1);
  if (Length(Paths) > 0) and (Paths[1] = ';') then
    Delete(Paths, 1, 1);
  if (Length(Paths) > 0) and (Paths[Length(Paths)] = ';') then
    Delete(Paths, Length(Paths), 1);

  RegWriteExpandStringValue(RootKey, SubKey, 'Path', Paths);
end;

procedure CurPageChanged(CurPageID: Integer);
begin
  if CurPageID = wpInfoBefore then
    WizardForm.NextButton.Enabled := DisclaimerAcceptCheck.Checked;
  if CurPageID = wpSelectTasks then
  begin
    if not TaskHoverTimerActive then
    begin
      SetTimer(WizardForm.Handle, 1001, 120, CreateCallback(@UpdateTaskHintAtCursor));
      TaskHoverTimerActive := True;
    end;
  end
  else if TaskHoverTimerActive then
  begin
    KillTimer(WizardForm.Handle, 1001);
    TaskHoverTimerActive := False;
  end;
end;

procedure DeinitializeSetup();
begin
  if TaskHoverTimerActive then
  begin
    KillTimer(WizardForm.Handle, 1001);
    TaskHoverTimerActive := False;
  end;
end;

procedure CurStepChanged(CurStep: TSetupStep);
begin
  if CurStep = ssInstall then
    StopRunningDaemon()
  else if CurStep = ssPostInstall then
  begin
    WriteInstallerSeed();
    if WizardIsTaskSelected('addtopath') then
      EnvAddPath(ExpandConstant('{app}'));
    if WizardIsTaskSelected('firewallrule') then
      ConfigureWindowsFirewallRule(True);
    if WizardIsTaskSelected('defenderexcl') then
      ConfigureDefenderExclusion();
    ExtractDownloadedFfmpeg();
    InstallDownloadedVcRedist();
  end;
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
var
  DataDir: string;
begin
  if CurUninstallStep = usUninstall then
  begin
    StopRunningDaemon();
    EnvRemovePath(ExpandConstant('{app}'));
    ConfigureWindowsFirewallRule(False);
  end
  else if CurUninstallStep = usPostUninstall then
  begin
    DataDir := ExpandConstant('{localappdata}\eMuleRust');
    if DirExists(DataDir) and (not UninstallSilent) then
    begin
      if MsgBox(
        '¿Deseas eliminar también la configuración y la base de datos de Videodrome en "' + DataDir + '"?' + #13#10 +
        '(Selecciona No para conservar tus descargas, biblioteca y ajustes).',
        mbConfirmation, MB_YESNO or MB_DEFBUTTON2
      ) = IDYES then
      begin
        DelTree(DataDir, True, True, True);
      end;
    end;
  end;
end;

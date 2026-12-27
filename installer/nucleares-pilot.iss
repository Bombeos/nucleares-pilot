; Setup of Nucleares Pilot (Inno Setup 6.7 or later).
;
; Puts the compiled program in the player's own folder, without administrator rights: the pilot must be
; able to replace its .exe there (update button, src/update/release.rs) and to write its settings and logs
; (data folder). Nothing else to install, neither Rust nor any library.
;
; GitHub builds it for each version (.github/workflows/release.yml). To try it locally:
;     ISCC /DVersion=0.1.0 installer\nucleares-pilot.iss

#ifndef Version
  #error Missing version number: /DVersion=0.1.12
#endif
#ifndef Program
  #define Program "target\release\nucleares-pilot.exe"
#endif

#define Name "Nucleares Pilot"
#define Exe "nucleares-pilot.exe"
; Never change this identifier: it links a new version to the one already installed.
#define Id "7D0B6C3E-52F4-4E0B-9B57-2C1E8A64F9D3"
#define Repo "https://github.com/Bombeos/nucleares-pilot"

[Setup]
AppId={{{#Id}}
AppName={#Name}
AppVersion={#Version}
AppVerName={#Name}
AppPublisher=Bombeos
AppPublisherURL={#Repo}
AppSupportURL={#Repo}/issues
AppUpdatesURL={#Repo}/releases/latest
VersionInfoVersion={#Version}
VersionInfoDescription={#Name} setup

PrivilegesRequired=lowest
DefaultDirName={localappdata}\Programs\{#Name}
; The compiled program needs 64-bit Windows 10 or later.
MinVersion=10.0
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
; If the pilot is open, the player closes it (PrepareToInstall): it may be running the plant.
CloseApplications=no

SourceDir=..
OutputDir=target\setup
OutputBaseFilename=nucleares-pilot-setup-{#Version}
Compression=lzma2/max
SolidCompression=yes

DisableWelcomePage=no
DisableProgramGroupPage=yes
DisableReadyPage=yes
; English first whatever the language of Windows, and the player can pick another one.
LanguageDetectionMethod=none
ShowLanguageDialog=yes
UninstallDisplayName={#Name}
UninstallDisplayIcon={app}\nucleares-pilot.ico

SetupIconFile=installer\nucleares-pilot.ico
WizardStyle=modern dark windows11
WizardBackColor=#131519
WizardImageBackColor=#0b0c0f
WizardSmallImageBackColor=#131519
WizardImageFile=installer\panel-100.png,installer\panel-150.png,installer\panel-200.png
WizardSmallImageFile=installer\badge-100.png,installer\badge-150.png,installer\badge-200.png

[Languages]
Name: "en"; MessagesFile: "compiler:Default.isl"
Name: "fr"; MessagesFile: "compiler:Languages\French.isl"

[Messages]
fr.WelcomeLabel1=Bienvenue dans Nucleares Pilot
fr.WelcomeLabel2=Tableau de bord et pilote automatique pour le jeu Nucleares.%n%nTout est fourni, il n'y a rien d'autre à installer.%n%nLe pilote se tient ensuite à jour tout seul : un bandeau te prévient quand une nouvelle version sort, et tu l'installes en un clic.%n%nProjet de joueur, non officiel. Travaille sur une copie de ta sauvegarde.
fr.ClickNext=Clique sur Suivant pour continuer, ou sur Annuler pour quitter.
fr.SelectDirBrowseLabel=Clique sur Suivant pour continuer, ou sur Parcourir pour choisir un autre dossier.
fr.SelectTasksLabel2=Coche ce que le setup doit ajouter, puis clique sur Suivant.
fr.ClickFinish=Clique sur Terminer pour fermer le setup.
fr.FinishedHeadingLabel=Nucleares Pilot est installé
fr.FinishedLabel=Dans Nucleares, charge ta partie et démarre le serveur web depuis la tablette du jeu : touche T, onglet Status, port 8785.%n%nOuvre ensuite Nucleares Pilot : tout est sur OFF au départ, rien n'est envoyé au jeu sans ton accord.
fr.FinishedLabelNoIcons=Dans Nucleares, charge ta partie et démarre le serveur web depuis la tablette du jeu : touche T, onglet Status, port 8785.%n%nOuvre ensuite Nucleares Pilot : tout est sur OFF au départ, rien n'est envoyé au jeu sans ton accord.
en.WelcomeLabel1=Welcome to Nucleares Pilot
en.WelcomeLabel2=An unofficial dashboard and autopilot for the game Nucleares.%n%nEverything is included, there is nothing else to install.%n%nThe pilot then keeps itself up to date: a banner tells you when a new version is out, and one click installs it.%n%nThis is a fan project. Please work on a copy of your save.
en.FinishedHeadingLabel=Nucleares Pilot is installed
en.FinishedLabel=In Nucleares, load your game and start the web server from the in-game tablet: T key, Status tab, port 8785.%n%nThen open Nucleares Pilot: everything starts on OFF, nothing is sent to the game until you say so.
en.FinishedLabelNoIcons=In Nucleares, load your game and start the web server from the in-game tablet: T key, Status tab, port 8785.%n%nThen open Nucleares Pilot: everything starts on OFF, nothing is sent to the game until you say so.

[CustomMessages]
fr.ProtectedFolder=Le pilote ne pourrait ni se mettre à jour ni enregistrer tes réglages dans ce dossier, car Windows le protège. Choisis-en un autre, par exemple celui proposé au départ.
en.ProtectedFolder=The pilot could not update itself or save your settings in this folder, because Windows protects it. Please pick another one, such as the one suggested at first.
fr.PilotOpen=Nucleares Pilot est encore ouvert. Ferme-le, puis clique sur Recommencer.
en.PilotOpen=Nucleares Pilot is still open. Close it, then click Try again.
fr.DeleteData=Effacer aussi tes réglages, ce que le pilote a appris de ta centrale et les journaux de tes parties ?%n%nRéponds Non pour les retrouver si tu le réinstalles.
en.DeleteData=Also delete your settings, what the pilot learned about your plant and your session logs?%n%nAnswer No to get them back if you reinstall it.

[Tasks]
Name: "desktop"; Description: "{cm:CreateDesktopIcon}"

[InstallDelete]
; Left over from the pilot's own updates: it only keeps the previous version as a fallback.
Type: files; Name: "{app}\nucleares-pilot-ancien*.exe"
Type: files; Name: "{app}\nucleares-pilot-nouveau.exe"

[Files]
; ignoreversion: whatever the version already there, the player gets the one of this setup.
Source: "{#Program}"; DestDir: "{app}"; DestName: "{#Exe}"; Flags: ignoreversion
Source: "installer\nucleares-pilot.ico"; DestDir: "{app}"; Flags: ignoreversion
Source: "LICENSE"; DestDir: "{app}"; DestName: "LICENSE.txt"; Flags: ignoreversion
Source: "src\ui\fonts\LICENCES.txt"; DestDir: "{app}"; DestName: "FONT_LICENSES.txt"; Flags: ignoreversion

[Icons]
; WorkingDir matters: the pilot keeps data\ in the folder it is started from (src/config.rs).
Name: "{autoprograms}\{#Name}"; Filename: "{app}\{#Exe}"; WorkingDir: "{app}"; IconFilename: "{app}\nucleares-pilot.ico"
Name: "{autodesktop}\{#Name}"; Filename: "{app}\{#Exe}"; WorkingDir: "{app}"; IconFilename: "{app}\nucleares-pilot.ico"; Tasks: desktop

[Run]
Filename: "{app}\{#Exe}"; WorkingDir: "{app}"; Description: "{cm:LaunchProgram,{#Name}}"; Flags: nowait postinstall skipifsilent

[UninstallDelete]
Type: files; Name: "{app}\nucleares-pilot-ancien*.exe"
Type: files; Name: "{app}\nucleares-pilot-nouveau.exe"

[Code]
{ True if the folder is, or is inside, one that Windows reserves for administrators. }
function IsProtected(Folder: String): Boolean;
var
  Roots: array of String;
  I: Integer;
begin
  Roots := [ExpandConstant('{commonpf32}'), ExpandConstant('{commonpf64}'), ExpandConstant('{win}')];
  Result := False;
  for I := 0 to GetArrayLength(Roots) - 1 do
    if Pos(Lowercase(AddBackslash(Roots[I])), Lowercase(AddBackslash(Folder))) = 1 then
      Result := True;
end;

function NextButtonClick(CurPageID: Integer): Boolean;
begin
  Result := (CurPageID <> wpSelectDir) or not IsProtected(WizardDirValue);
  if not Result then
    SuppressibleMsgBox(CustomMessage('ProtectedFolder'), mbError, MB_OK, IDOK);
end;

{ The pilot updates itself, so the version number shown by Windows would soon be wrong. }
procedure CurStepChanged(CurStep: TSetupStep);
begin
  if CurStep = ssDone then
    RegDeleteValue(HKCU, 'Software\Microsoft\Windows\CurrentVersion\Uninstall\{{#Id}}_is1', 'DisplayVersion');
end;

{ Windows refuses to open a running program for writing. }
function IsRunning(FileName: String): Boolean;
var
  Stream: TFileStream;
begin
  Result := False;
  if not FileExists(FileName) then
    Exit;
  try
    Stream := TFileStream.Create(FileName, fmOpenReadWrite or fmShareDenyNone);
    Stream.Free;
  except
    Result := True;
  end;
end;

{ The pilot, under its usual name or that of a previous version (src/update/release.rs). }
function PilotOpen: Boolean;
var
  Found: TFindRec;
begin
  Result := False;
  if FindFirst(ExpandConstant('{app}\nucleares-pilot*.exe'), Found) then
    try
      repeat
        if IsRunning(ExpandConstant('{app}\') + Found.Name) then
          Result := True;
      until not FindNext(Found);
    finally
      FindClose(Found);
    end;
end;

{ Asks to close the pilot, as many times as needed. False if the player gives up. }
function PilotClosed: Boolean;
begin
  Result := True;
  while Result and PilotOpen do
    Result := SuppressibleMsgBox(CustomMessage('PilotOpen'), mbError, MB_RETRYCANCEL, IDCANCEL) = IDRETRY;
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
begin
  Result := '';
  if not PilotClosed then
    Result := CustomMessage('PilotOpen');
end;

function InitializeUninstall: Boolean;
begin
  Result := PilotClosed;
end;

{ The data is only deleted if the player agrees; a silent uninstall keeps it. }
procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
var
  Data: String;
begin
  Data := ExpandConstant('{app}\data');
  if (CurUninstallStep = usPostUninstall) and DirExists(Data) then
    if SuppressibleMsgBox(CustomMessage('DeleteData'), mbConfirmation, MB_YESNO or MB_DEFBUTTON2, IDNO) = IDYES then
    begin
      DelTree(Data, True, True, True);
      RemoveDir(ExpandConstant('{app}'));
    end;
end;

# Builds the installer for Windows and tries it out on a clean runner.
$ErrorActionPreference = 'Stop'
Set-Location "$PSScriptRoot/.."
$version = [regex]::Match((Get-Content -Raw Cargo.toml), '(?m)^version = "(\d+\.\d+\.\d+)"').Groups[1].Value
if (!$version) { throw 'No version in Cargo.toml' }
New-Item -ItemType Directory -Force target/dist | Out-Null
# The C runtime goes into the app: a clean Windows does not have it.
$env:RUSTFLAGS = '-C target-feature=+crt-static'
cargo +stable build --release --locked
if ($LASTEXITCODE) { throw 'Build failed' }
$app = "$PWD\target\release\foldarion.exe"
$text = [Text.Encoding]::Latin1.GetString([IO.File]::ReadAllBytes($app))
# build.rs only warns if it finds no resource compiler.
if ([Diagnostics.FileVersionInfo]::GetVersionInfo($app).ProductVersion -ne $version) { throw 'The app has no icon and version' }
if ($text -match '(?i)(vcruntime|msvcp)\d+[\w]*\.dll') { throw "The app needs $($Matches[0])" }

$compiler = "${env:ProgramFiles(x86)}\NSIS\makensis.exe"
if (!(Test-Path $compiler)) {
    choco install nsis -y --no-progress
    if ($LASTEXITCODE) { throw 'NSIS installation failed' }
}
& $compiler /V2 /WX "/DVERSION=$version" "/DROOT=$PWD" scripts/foldarion.nsi
if ($LASTEXITCODE) { throw 'Installer compilation failed' }

# From here on it changes the user's own copy.
if (!$env:CI) { Write-Host 'Not tried out: this is not a CI runner'; exit }
$setup = "target\dist\Foldarion-$version-x64-setup.exe"
$folder = "$env:LOCALAPPDATA\Programs\Foldarion"
$settings = "$env:APPDATA\Foldarion"
$key = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\Foldarion'
function Start-Setup($file) { (Start-Process $file -ArgumentList '/S' -Wait -PassThru).ExitCode }
function Assert($condition, $message) { if (!$condition) { throw $message } }
Assert (!(Test-Path $folder)) 'A clean runner is needed'

New-Item -ItemType Directory -Force $settings | Out-Null
Set-Content "$settings\mark" 'kept'

Assert (!(Start-Setup $setup)) 'Installation failed'
Assert ((Get-FileHash "$folder\Foldarion.exe").Hash -eq (Get-FileHash $app).Hash) 'Another app was installed'
Assert ((Get-ItemProperty $key).DisplayVersion -eq $version) 'Windows shows another version'
$answer = "$env:RUNNER_TEMP\version.txt"
$process = Start-Process "$folder\Foldarion.exe" -ArgumentList '--version' -Wait -PassThru -RedirectStandardOutput $answer
$answer = (Get-Content -Raw $answer).Trim()
Write-Host $answer
Assert (!$process.ExitCode -and $answer -eq "Foldarion $version") 'The app does not start'

# A running app is neither ended nor replaced.
$process = Start-Process "$folder\Foldarion.exe" -PassThru
Start-Sleep 10
Assert (!$process.HasExited) "The app ended with $($process.ExitCode)"
Assert ((Start-Setup $setup) -eq 2) 'The installer ignores a running app'
Assert (!$process.HasExited) 'The installer ended the app'
Stop-Process $process
$process.WaitForExit()

Assert (!(Start-Setup "$folder\uninstall.exe")) 'Uninstall failed'
# The uninstaller goes on in a copy of itself.
for ($i = 0; $i -lt 50 -and (Test-Path $folder); $i++) { Start-Sleep -Milliseconds 200 }
Assert (!(Test-Path $folder) -and !(Test-Path $key)) 'Something is left after uninstalling'
Assert (Test-Path "$settings\mark") 'Uninstalling removed the settings'
Write-Host "$setup is ready"

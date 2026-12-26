# Runs the real app: compresses a folder, takes screenshots, and updates itself from a fake release.
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Drawing, System.Windows.Forms
Add-Type @'
using System; using System.Runtime.InteropServices;
public static class Native {
    public struct Rect { public int L, T, R, B; }
    [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr w, out Rect r);
    [DllImport("user32.dll")] public static extern bool PrintWindow(IntPtr w, IntPtr dc, uint flags);
    [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern IntPtr SendMessageTimeout(IntPtr w, uint message, IntPtr wp, string lp, uint flags, uint wait, out IntPtr result);
    [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr w);
    [DllImport("user32.dll")] public static extern bool PostMessage(IntPtr w, uint message, IntPtr wp, IntPtr lp);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern IntPtr FindWindow(string type, string title);
}
'@
[Native]::SetProcessDPIAware() | Out-Null
$shots = New-Item -ItemType Directory -Force target/shots
$work = New-Item -ItemType Directory -Force (Join-Path $env:RUNNER_TEMP 'imagecom')
$release = Resolve-Path ../dist/Imagecom.exe
"Size: $([math]::Round((Get-Item $release).Length / 1MB, 2)) MB"

function Shot($process, $name) { $process.Refresh(); ShotWindow $process.MainWindowHandle $name }
function ShotWindow($window, $name) {
    $r = New-Object Native+Rect
    [Native]::GetWindowRect($window, [ref]$r) | Out-Null
    $b = New-Object Drawing.Bitmap ($r.R - $r.L), ($r.B - $r.T)
    $g = [Drawing.Graphics]::FromImage($b)
    $dc = $g.GetHdc()
    [Native]::PrintWindow($window, $dc, 2) | Out-Null
    $g.ReleaseHdc($dc)
    $b.Save((Join-Path $shots "$name.png"))
}

function Theme($light) {
    Set-ItemProperty 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Themes\Personalize' AppsUseLightTheme $light -Type DWord
    $result = [IntPtr]::Zero
    [Native]::SendMessageTimeout([IntPtr]0xffff, 0x1A, [IntPtr]::Zero, 'ImmersiveColorSet', 2, 2000, [ref]$result) | Out-Null
    Start-Sleep 1
}

# The app itself
$p = Start-Process $release -PassThru
Start-Sleep 3
Shot $p 'empty'
Theme 0; Shot $p 'empty-dark'; Theme 1
# About, from the system menu
[Native]::PostMessage($p.MainWindowHandle, 0x112, [IntPtr]0x10, [IntPtr]::Zero) | Out-Null; Start-Sleep 1
$about = [Native]::FindWindow('#32770', 'About Imagecom')
if ($about -eq [IntPtr]::Zero) { throw 'No About window' }
ShotWindow $about 'about'
[Native]::PostMessage($about, 0x466, [IntPtr]7, [IntPtr]::Zero) | Out-Null; Start-Sleep 1
$p.CloseMainWindow() | Out-Null
if (-not $p.WaitForExit(5000)) { throw 'The app did not close' }

$images = New-Item -ItemType Directory -Force "$work/images"
Copy-Item tests/fixtures/*.jpg, tests/fixtures/*.png, tests/fixtures/*.heic $images
$b = New-Object Drawing.Bitmap 2400, 1600
$g = [Drawing.Graphics]::FromImage($b)
$brush = New-Object Drawing.Drawing2D.LinearGradientBrush ([Drawing.Rectangle]::new(0, 0, 2400, 1600)), ([Drawing.Color]::Tomato), ([Drawing.Color]::SteelBlue), 45
$g.FillRectangle($brush, 0, 0, 2400, 1600)
$b.Save("$images/sunset.png"); $b.Save("$images/scan.tiff", [Drawing.Imaging.ImageFormat]::Tiff)
$p = Start-Process $release -ArgumentList "`"$images`"" -PassThru
Start-Sleep 25
Shot $p 'list'
# Switches while running, then uses the keyboard: to the list, to a row, and back to a setting.
Theme 0; Shot $p 'list-dark'; Theme 1
[Native]::SetForegroundWindow($p.MainWindowHandle) | Out-Null
[Windows.Forms.SendKeys]::SendWait('{TAB}{TAB}{TAB}{TAB}{TAB}{DOWN}{DOWN}'); Start-Sleep 1
[Windows.Forms.SendKeys]::SendWait('+{TAB}+{TAB}{RIGHT}'); Start-Sleep 1
Shot $p 'keyboard'
"Memory: $([math]::Round($p.PrivateMemorySize64 / 1MB, 1)) MB"
Get-ChildItem $images | Format-Table Name, Length
if (-not (Test-Path "$images/sunset-min*")) { throw 'No output' }
$p.CloseMainWindow() | Out-Null
if (-not $p.WaitForExit(5000)) { throw 'The app did not close' }

# Updating, with a throwaway key and a local server
$bash = 'C:\Program Files\Git\bin\bash.exe'
$feed = New-Item -ItemType Directory -Force "$work/feed/9.9.9"
Push-Location $work
& $bash -c 'openssl ecparam -name prime256v1 -genkey -noout -out key.pem && openssl ec -in key.pem -pubout -outform DER | tail -c 64 > key.bin'
Pop-Location
$env:IMAGECOM_UPDATE_KEY = "$work/key.bin"
$env:IMAGECOM_FEED = 'http://127.0.0.1:8123'
foreach ($v in '1.0.0', '9.9.9') {
    $env:IMAGECOM_VERSION = $v
    cargo build --release --locked --target-dir target/update
    if ($LASTEXITCODE) { throw 'build' }
    Copy-Item target/update/release/imagecom.exe "$work/$v.exe"
}
Copy-Item "$work/9.9.9.exe" "$feed/Imagecom.exe"
Set-Content "$work/feed/latest" '{"tag_name":"9.9.9"}'
& $bash ./sign.sh 9.9.9 "$($feed.FullName -replace '\\', '/')/Imagecom.exe" "$("$work" -replace '\\', '/')/key.pem"
$server = Start-Process python -ArgumentList '-m', 'http.server', '8123', '--bind', '127.0.0.1', '-d', "$work/feed" -PassThru -WindowStyle Hidden
Start-Sleep 2

$home1 = New-Item -ItemType Directory -Force "$work/app"
$app = "$home1\Imagecom.exe"
function Version { (Get-Item $app).VersionInfo.ProductVersion }
function Running { @(Get-Process Imagecom -ErrorAction SilentlyContinue | Where-Object Path -eq $app) }
function Fresh { Remove-Item "$home1/*" -Force; Copy-Item "$work/1.0.0.exe" $app; Start-Process $app -ArgumentList '--background' -PassThru }
function Expect($what, $want) { $v = Version; "$what -> $v, running: $((Running).Count), files: $((Get-ChildItem $home1).Name -join ', ')"; if ($v -ne $want) { throw $what } }

$p = Fresh; Start-Sleep 4; Expect 'Before quitting' '1.0.0'
$p.CloseMainWindow() | Out-Null; $p.WaitForExit(5000) | Out-Null; Start-Sleep 1
Expect 'Quit' '9.9.9'
if ((Running).Count) { throw 'Should stay closed' }

$p = Fresh; Start-Sleep 14; Expect 'Left unused' '9.9.9'
if ((Running).Count -ne 1) { throw 'Should have reopened' }
Running | Stop-Process; Start-Sleep 1

$bytes = [IO.File]::ReadAllBytes("$feed/Imagecom.exe"); $bytes[5000] = $bytes[5000] -bxor 1; [IO.File]::WriteAllBytes("$feed/Imagecom.exe", $bytes)
$p = Fresh; Start-Sleep 12; Expect 'Changed download' '1.0.0'
Shot (Running)[0] 'update-button'
Running | Stop-Process
$server | Stop-Process

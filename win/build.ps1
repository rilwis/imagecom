# .\build.ps1        builds ..\dist\Imagecom.exe
# .\build.ps1 test   runs the tests
$ErrorActionPreference = 'Stop'
Push-Location $PSScriptRoot
try {
    if ($args[0] -eq 'test') {
        cargo test --release --locked -- --nocapture --test-threads 4
        exit $LASTEXITCODE
    }
    cargo build --release --locked
    if ($LASTEXITCODE) { exit $LASTEXITCODE }
    New-Item -ItemType Directory -Force ..\dist | Out-Null
    Copy-Item target\release\imagecom.exe ..\dist\Imagecom.exe
    "$([math]::Round((Get-Item ..\dist\Imagecom.exe).Length / 1MB, 2)) MB  dist\Imagecom.exe"
} finally { Pop-Location }

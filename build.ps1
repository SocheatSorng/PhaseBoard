# One-command build: checks, tests, audit, then a release exe in dist\.
$ErrorActionPreference = 'Stop'
Set-Location $PSScriptRoot

function Invoke-Step($name, [scriptblock]$cmd) {
    Write-Host "==> $name"
    & $cmd
    if ($LASTEXITCODE -ne 0) { throw "$name failed (exit $LASTEXITCODE)" }
}

Invoke-Step 'format check' { cargo fmt --check }
Invoke-Step 'clippy' { cargo clippy --all-targets --locked -- -D warnings }
Invoke-Step 'tests' { cargo test --locked }
Invoke-Step 'dependency audit' { cargo deny check }
Invoke-Step 'release build' { cargo build --release --locked }

New-Item -ItemType Directory -Force dist | Out-Null
Copy-Item target\release\phaseboard.exe dist\phaseboard.exe -Force
Copy-Item LICENSE, THIRD-PARTY-NOTICES.md dist\ -Force
Write-Host "Built dist\phaseboard.exe"

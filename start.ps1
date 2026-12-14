$ErrorActionPreference = 'Stop'
Set-Location $PSScriptRoot
& cargo build --release --locked
if ($LASTEXITCODE -ne 0) { throw 'Rust build failed' }
& "$PSScriptRoot\target\release\echo-dot-receiver.exe"
if ($LASTEXITCODE -ne 0) { throw 'Receiver exited with an error' }

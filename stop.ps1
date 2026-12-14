$ErrorActionPreference = 'Stop'
$pidFile = Join-Path $PSScriptRoot 'receiver.pid'
if (Test-Path -LiteralPath $pidFile) {
    $receiverId = [int](Get-Content -LiteralPath $pidFile)
    $receiverProcess = Get-Process -Id $receiverId -ErrorAction SilentlyContinue
    $expectedPython = Join-Path $PSScriptRoot '.venv\Scripts\python.exe'
    $expectedRust = Join-Path $PSScriptRoot 'target\release\echo-dot-receiver.exe'
    $expectedDebug = Join-Path $PSScriptRoot 'target\debug\echo-dot-receiver.exe'
    if ($receiverProcess -and $receiverProcess.Path -in @($expectedPython, $expectedRust, $expectedDebug)) {
        Stop-Process -Id $receiverId
        Write-Host 'Receiver stopped.'
        Remove-Item -LiteralPath $pidFile
    }
}

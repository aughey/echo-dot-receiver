$ErrorActionPreference = 'Stop'
$pidFile = Join-Path $PSScriptRoot 'receiver.pid'
if (Test-Path -LiteralPath $pidFile) {
    $receiverId = [int](Get-Content -LiteralPath $pidFile)
    $receiverProcess = Get-Process -Id $receiverId -ErrorAction SilentlyContinue
    $expectedPython = Join-Path $PSScriptRoot '.venv\Scripts\python.exe'
    if ($receiverProcess -and $receiverProcess.Path -eq $expectedPython) {
        Stop-Process -Id $receiverId
        Write-Host 'Receiver stopped.'
    }
}

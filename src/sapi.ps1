param([Parameter(Mandatory=$true)][string]$TextPath, [Parameter(Mandatory=$true)][string]$OutputPath)
$ErrorActionPreference = 'Stop'
$voice = $stream = $null
try {
    $voice = New-Object -ComObject SAPI.SpVoice
    $stream = New-Object -ComObject SAPI.SpFileStream
    $stream.Format.Type = 18
    $stream.Open($OutputPath, 3, $false)
    $voice.AudioOutputStream = $stream
    $text = [System.IO.File]::ReadAllText($TextPath)
    $null = $voice.Speak($text, 16)
} finally {
    if ($stream) { $stream.Close(); [void][System.Runtime.InteropServices.Marshal]::ReleaseComObject($stream) }
    if ($voice) { [void][System.Runtime.InteropServices.Marshal]::ReleaseComObject($voice) }
}

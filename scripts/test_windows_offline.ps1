param(
    [Parameter(Mandatory = $true)][string] $Executable,
    [Parameter(Mandatory = $true)][string] $Fixture
)

$ErrorActionPreference = 'Stop'
$launcherPath = (Resolve-Path -LiteralPath $Executable).Path
$fixturePath = (Resolve-Path -LiteralPath $Fixture).Path
$extension = [IO.Path]::GetExtension($fixturePath)
if ($extension -notin @('.mp4', '.mov')) {
    throw 'Use a synthetic HEVC MP4 or MOV fixture.'
}

$work = Join-Path ([IO.Path]::GetTempPath()) ('invoice-release-' + [Guid]::NewGuid().ToString('N'))
[void] [IO.Directory]::CreateDirectory($work)

function Invoke-Probe {
    param([string] $Video, [string] $Pdf, [bool] $ShouldSucceed)

    $start = [Diagnostics.ProcessStartInfo]::new($isolatedExecutable)
    $start.WorkingDirectory = $work
    $start.UseShellExecute = $false
    $start.CreateNoWindow = $true
    $start.RedirectStandardError = $true
    # Prevent a machine-wide FFmpeg installation from satisfying this test.
    $start.Environment['PATH'] = "$env:SystemRoot\System32;$env:SystemRoot"
    $start.Environment['LOCALAPPDATA'] = $runtimeRoot
    foreach ($value in @('--verify-offline', $Video, $Pdf, '測試品名', 'AB00001234', '1000x300')) {
        $start.ArgumentList.Add($value)
    }
    $process = [Diagnostics.Process]::Start($start)
    try {
        $stderr = $process.StandardError.ReadToEndAsync()
        if (!$process.WaitForExit(120000)) {
            $process.Kill($true)
            $process.WaitForExit()
            throw 'Timed out verifying the Windows release executable.'
        }
        if (($process.ExitCode -eq 0) -ne $ShouldSucceed) {
            throw "Unexpected verification exit code $($process.ExitCode). $($stderr.GetAwaiter().GetResult())"
        }
        if (@(Get-ChildItem -LiteralPath $runtimeRoot -Force).Count -ne 0) {
            throw 'The launcher did not clean up its extracted runtime.'
        }
    } finally {
        $process.Dispose()
    }
}

try {
    $isolatedExecutable = Join-Path $work 'InvoiceCapture-Offline.exe'
    $video = Join-Path $work ('mock-video' + $extension)
    $pdf = Join-Path $work 'mock-output.pdf'
    $runtimeRoot = Join-Path $work 'runtime'
    [void] [IO.Directory]::CreateDirectory($runtimeRoot)
    Copy-Item -LiteralPath $launcherPath -Destination $isolatedExecutable
    Copy-Item -LiteralPath $fixturePath -Destination $video
    $sourceHash = (Get-FileHash -LiteralPath $video).Hash

    # The unpacked application decodes the video, runs OCR, exports the PDF,
    # and reopens it to verify one screenshot page, its XMP and text layer, and 1000x300 pixels.
    # The HEVC stream stores 500x300 pixels at a sample aspect ratio of 2:1.
    # It also checks field label normalization against a separate synthetic string.
    Invoke-Probe -Video $video -Pdf $pdf -ShouldSucceed $true
    if ((Get-FileHash -LiteralPath $video).Hash -ne $sourceHash) {
        throw 'The verification video changed.'
    }
    $stream = [IO.File]::OpenRead($pdf)
    try {
        $header = [byte[]]::new(5)
        if ($stream.Read($header, 0, $header.Length) -ne $header.Length -or
            [Text.Encoding]::ASCII.GetString($header) -ne '%PDF-') {
            throw 'The release executable did not produce a PDF.'
        }
    } finally {
        $stream.Dispose()
    }

    $badVideo = Join-Path $work 'mock-invalid.mov'
    $badPdf = Join-Path $work 'invalid-output.pdf'
    [IO.File]::WriteAllText($badVideo, 'Not a media file.')
    Invoke-Probe -Video $badVideo -Pdf $badPdf -ShouldSucceed $false
    if (Test-Path -LiteralPath $badPdf) {
        throw 'The failed decode published a PDF.'
    }
    Write-Output 'Windows synthetic executable smoke passed: HEVC preview and capture with non-square samples, local OCR, field label normalization, searchable PDF, invalid input.'
    Write-Output 'The test restricts PATH; it does not disconnect the Windows runner from the network.'
} finally {
    Remove-Item -LiteralPath $work -Recurse -Force
}

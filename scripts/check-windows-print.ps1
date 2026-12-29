# CC0 1.0 Universal plus a Grant of Patent License. See LICENSE.md.
# Run the desktop app's Windows print adapter (crates/moqui-desktop/src/printing/windows.ps1) against two throw-away
# queues whose port is a file, so nothing needs a printer: "Microsoft Print to PDF" for a PDF and a PNG label, "Generic /
# Text Only" for ZPL II, which has to arrive byte for byte. The windows workflow runs it. By hand it needs an elevated
# Windows PowerShell; it removes the queues and ports it made.
$ErrorActionPreference = 'Stop'
# Without this .NET may put a byte order mark before the job on stdin, which Rust does not.
[Console]::InputEncoding = [Text.UTF8Encoding]::new($false)
$adapter = [IO.File]::ReadAllText((Join-Path $PSScriptRoot '..\crates\moqui-desktop\src\printing\windows.ps1'))
$powershell = Join-Path $env:SystemRoot 'System32\WindowsPowerShell\v1.0\powershell.exe'
$work = Join-Path ([IO.Path]::GetTempPath()) ('moqui-print-' + [Guid]::NewGuid().ToString('N'))
$pages = @{ name = 'MR Moqui check pages'; driver = 'Microsoft Print To PDF'; port = (Join-Path $work 'pages.out') }
$raw = @{ name = 'MR Moqui check raw'; driver = 'Generic / Text Only'; port = (Join-Path $work 'raw.out') }

# As windows.rs starts it: no profile, no window, the adapter as -Command, the job as JSON on stdin.
function Invoke-Adapter([string]$json) {
    $start = [Diagnostics.ProcessStartInfo]::new($powershell)
    $start.Arguments = '-NoProfile -NonInteractive -Command "' + $adapter.Replace('"', '\"') + '"'
    $start.UseShellExecute = $false
    $start.CreateNoWindow = $true
    $start.RedirectStandardInput = $start.RedirectStandardOutput = $start.RedirectStandardError = $true
    $process = [Diagnostics.Process]::Start($start)
    $errors = $process.StandardError.ReadToEndAsync()
    $output = $process.StandardOutput.ReadToEndAsync()
    $process.StandardInput.Write($json)
    $process.StandardInput.Close()
    if (!$process.WaitForExit(120000)) { $process.Kill(); throw 'The adapter did not end in 120 s' }
    @{ code = $process.ExitCode; out = $output.Result.Trim(); err = $errors.Result }
}

function Submit-Job($queue, [string]$format, [byte[]]$data, $media) {
    if (Test-Path $queue.port) { Remove-Item $queue.port }
    $job = @{ queue = $queue.name; label = $true; format = $format; copies = 1; media = $media
        data = [Convert]::ToBase64String($data) }
    $result = Invoke-Adapter (ConvertTo-Json $job -Compress)
    if ($result.code -ne 0) { throw "$format on $($queue.name) failed: $($result.err)" }
    # The spooler writes the file after the adapter ends: wait until it has bytes and no writer.
    for ($i = 0; $i -lt 120; $i++) {
        try {
            $file = [IO.File]::Open($queue.port, 'Open', 'Read', 'None')
            try { $length = $file.Length } finally { $file.Dispose() }
            if ($length -gt 0) { return @{ id = $result.out; bytes = [IO.File]::ReadAllBytes($queue.port) } }
        } catch { } # not written yet, or still open: tried again, and the throw below ends it
        Start-Sleep -Milliseconds 500
    }
    throw "$format on $($queue.name) left no output"
}

function Assert-Pdf([string]$name, $result) {
    if ([Text.Encoding]::ASCII.GetString($result.bytes, 0, 5) -ne '%PDF-') { throw "$name did not print as a PDF" }
    Write-Output "$name printed ($($result.bytes.Length) bytes)"
}

# A 4 x 6 inch page of text, its offsets counted as the app's own test page has them (host.rs, sample).
function New-LabelPdf {
    $text = "BT /F1 15 Tf 24 360 Td (MR Moqui printer test) Tj ET`n"
    $objects = '<</Type/Catalog/Pages 2 0 R>>', '<</Type/Pages/Count 1/Kids[3 0 R]>>',
        '<</Type/Page/Parent 2 0 R/MediaBox[0 0 288 432]/Resources<</Font<</F1 4 0 R>>>>/Contents 5 0 R>>',
        '<</Type/Font/Subtype/Type1/BaseFont/Helvetica>>', "<</Length $($text.Length)>>`nstream`n${text}endstream"
    $pdf = "%PDF-1.4`n"
    $table = "xref`n0 6`n0000000000 65535 f `n"
    for ($i = 0; $i -lt $objects.Count; $i++) {
        $table += ('{0:D10} 00000 n ' -f $pdf.Length) + "`n"
        $pdf += "$($i + 1) 0 obj`n$($objects[$i])`nendobj`n"
    }
    $end = $pdf.Length
    [Text.Encoding]::ASCII.GetBytes("$pdf${table}trailer`n<</Root 1 0 R/Size 6>>`nstartxref`n$end`n%%EOF`n")
}

function New-LabelPng {
    Add-Type -AssemblyName System.Drawing
    $bitmap = [Drawing.Bitmap]::new(812, 1218)
    $graphics = [Drawing.Graphics]::FromImage($bitmap)
    $graphics.Clear([Drawing.Color]::White)
    $graphics.FillRectangle([Drawing.Brushes]::Black, 40, 40, 300, 300)
    $graphics.Dispose()
    $stream = [IO.MemoryStream]::new()
    $bitmap.Save($stream, [Drawing.Imaging.ImageFormat]::Png)
    $bitmap.Dispose()
    , $stream.ToArray()
}

New-Item -ItemType Directory $work | Out-Null
try {
    Start-Service Spooler
    foreach ($queue in $pages, $raw) {
        if (!(Get-PrinterDriver -Name $queue.driver -ErrorAction SilentlyContinue)) { Add-PrinterDriver -Name $queue.driver }
        Add-PrinterPort -Name $queue.port
        Add-Printer -Name $queue.name -DriverName $queue.driver -PortName $queue.port
    }

    $listed = Invoke-Adapter ''
    if ($listed.code -ne 0) { throw "Listing printers failed: $($listed.err)" }
    $names = ConvertFrom-Json $listed.out
    foreach ($queue in $pages, $raw) {
        if ($names -cnotcontains $queue.name) { throw "$($queue.name) is not in the list: $($listed.out)" }
    }
    Write-Output "Listed $(@($names).Count) printers"

    Assert-Pdf 'A PDF label' (Submit-Job $pages 'pdf' (New-LabelPdf) @(101.6, 152.4))
    Assert-Pdf 'A PNG label' (Submit-Job $pages 'png' (New-LabelPng) @(101.6, 152.4))

    $zpl = [Text.Encoding]::ASCII.GetBytes('^XA^FO40,40^A0N,38,38^FDMR Moqui printer test^FS^XZ')
    $sent = Submit-Job $raw 'zpl' $zpl $null
    if ($sent.id -notmatch '^[1-9][0-9]*$') { throw "ZPL II answered no job id: $($sent.id)" }
    if ([Convert]::ToBase64String($sent.bytes) -cne [Convert]::ToBase64String($zpl)) { throw 'ZPL II was changed on its way' }
    Write-Output "ZPL II arrived unchanged (job $($sent.id))"

    # A queue that is not installed is refused, never another printer in its place.
    $missing = @{ queue = 'MR Moqui check none'; label = $true; format = 'zpl'; copies = 1; media = $null
        data = [Convert]::ToBase64String($zpl) }
    if ((Invoke-Adapter (ConvertTo-Json $missing -Compress)).code -eq 0) { throw 'A missing queue was accepted' }
    Write-Output 'A missing queue is refused'
} finally {
    foreach ($queue in $pages, $raw) {
        Remove-Printer -Name $queue.name -ErrorAction SilentlyContinue
        Remove-PrinterPort -Name $queue.port -ErrorAction SilentlyContinue
    }
    Remove-Item -Recurse -Force $work -ErrorAction SilentlyContinue
}

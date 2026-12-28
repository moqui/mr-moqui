# CC0 1.0 Universal plus a Grant of Patent License. See LICENSE.md.
# Windows PowerShell 5.1. Use the OS PDF renderer, GDI PrintDocument and the RAW spooler.
$ErrorActionPreference = 'Stop'
[Console]::InputEncoding = [Console]::OutputEncoding = [Text.UTF8Encoding]::new($false)
Add-Type -AssemblyName System.Drawing
$printers = @([Drawing.Printing.PrinterSettings]::InstalledPrinters)
$inputText = [Console]::In.ReadToEnd()
if (!$inputText) {
    [Console]::WriteLine((ConvertTo-Json -InputObject $printers -Compress))
    exit 0
}
$job = ConvertFrom-Json -InputObject $inputText
if ($printers -cnotcontains $job.queue) { throw 'Missing queue' }
$bytes = [Convert]::FromBase64String($job.data)
if ($job.format -eq 'zpl') {
    Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
public static class LabelSpool {
    [StructLayout(LayoutKind.Sequential, CharSet=CharSet.Unicode)]
    public struct Info { public string name, output, type; }
    [DllImport("winspool.drv", CharSet=CharSet.Unicode)]
    static extern bool OpenPrinter(string name, out IntPtr handle, IntPtr defaults);
    [DllImport("winspool.drv", CharSet=CharSet.Unicode)]
    static extern uint StartDocPrinter(IntPtr handle, uint level, ref Info info);
    [DllImport("winspool.drv")] static extern bool StartPagePrinter(IntPtr handle);
    [DllImport("winspool.drv")] static extern bool WritePrinter(IntPtr handle, byte[] bytes, int length, out int count);
    [DllImport("winspool.drv")] static extern bool EndPagePrinter(IntPtr handle);
    [DllImport("winspool.drv")] static extern bool EndDocPrinter(IntPtr handle);
    [DllImport("winspool.drv")] static extern bool AbortPrinter(IntPtr handle);
    [DllImport("winspool.drv")] static extern bool ClosePrinter(IntPtr handle);
    public static uint Send(string queue, byte[] bytes, int copies) {
        IntPtr handle;
        if (!OpenPrinter(queue, out handle, IntPtr.Zero)) throw new Exception();
        try {
            var info = new Info { name = "MR Moqui", type = "RAW" };
            uint id = StartDocPrinter(handle, 1, ref info);
            if (id == 0) throw new Exception();
            try {
                for (int i = 0; i < copies; i++) {
                    int n;
                    if (!StartPagePrinter(handle) || !WritePrinter(handle, bytes, bytes.Length, out n)
                        || n != bytes.Length || !EndPagePrinter(handle)) throw new Exception();
                }
                if (!EndDocPrinter(handle)) throw new Exception();
                return id;
            } catch { AbortPrinter(handle); throw; }
        } finally { ClosePrinter(handle); }
    }
}
'@
    [Console]::WriteLine([LabelSpool]::Send($job.queue, $bytes, $job.copies))
    exit 0
}

$doc = [Drawing.Printing.PrintDocument]::new()
$doc.DocumentName = 'MR Moqui'
$doc.PrintController = [Drawing.Printing.StandardPrintController]::new()
$doc.PrinterSettings.PrinterName = $job.queue
if (!$doc.PrinterSettings.IsValid -or $doc.PrinterSettings.PrinterName -cne $job.queue) { throw 'Invalid queue' }
$doc.PrinterSettings.Copies = $job.copies
$doc.DefaultPageSettings.Color = !$job.label -and $doc.PrinterSettings.SupportsColor
$source = [IO.MemoryStream]::new($bytes, $false)
$script:pageNumber = 0
if ($job.format -eq 'pdf') {
    Add-Type -AssemblyName System.Runtime.WindowsRuntime
    $type = [Windows.Data.Pdf.PdfDocument, Windows.Data.Pdf, ContentType=WindowsRuntime]
    $null = [Windows.Data.Pdf.PdfPageRenderOptions, Windows.Data.Pdf, ContentType=WindowsRuntime]
    # PowerShell does not see which interface a WinRT object has, so each AsTask is found by its parameter.
    $asTasks = [System.WindowsRuntimeSystemExtensions].GetMethods() | Where-Object {
        $_.Name -eq 'AsTask' -and $_.GetParameters().Count -eq 1
    }
    $asTask = $asTasks | Where-Object { $_.GetParameters()[0].ParameterType.Name -eq 'IAsyncOperation`1' } | Select-Object -First 1
    $actionAsTask = $asTasks | Where-Object { $_.GetParameters()[0].ParameterType.Name -eq 'IAsyncAction' } | Select-Object -First 1
    $stream = [IO.WindowsRuntimeStreamExtensions]::AsRandomAccessStream($source)
    $pdf = $asTask.MakeGenericMethod($type).Invoke($null, @($type::LoadFromStreamAsync($stream))).GetAwaiter().GetResult()
    if ($pdf.PageCount -lt 1 -or $pdf.PageCount -gt 500) { throw 'Invalid page count' }
    if ($job.label) {
        for ($i=0; $i -lt $pdf.PageCount; $i++) {
            $page = $pdf.GetPage($i)
            $widthMm = $page.Size.Width * 25.4 / 96
            $heightMm = $page.Size.Height * 25.4 / 96
            $page.Dispose()
            if (!$job.media) { $job.media = @($widthMm, $heightMm) }
            if ([Math]::Abs($widthMm - $job.media[0]) -gt 1 -or [Math]::Abs($heightMm - $job.media[1]) -gt 1) {
                throw 'PDF label does not match the selected stock'
            }
        }
    }
}
if ($job.media) {
    $doc.DefaultPageSettings.PaperSize = [Drawing.Printing.PaperSize]::new('Custom',
        [int]($job.media[0] * 100 / 25.4), [int]($job.media[1] * 100 / 25.4))
}

$doc.add_PrintPage({
    param($sender, $event)
    $bitmapStream = $source
    if ($job.format -eq 'pdf') {
        $page = $pdf.GetPage($script:pageNumber)
        $w = $page.Size.Width * 100 / 96
        $h = $page.Size.Height * 100 / 96
        $options = [Windows.Data.Pdf.PdfPageRenderOptions]::new()
        $scale = [Math]::Min(3.0, 6000.0 / [Math]::Max($w,$h))
        $options.DestinationWidth = [uint32]($w * $scale)
        $options.DestinationHeight = [uint32]($h * $scale)
        $bitmapStream = [IO.MemoryStream]::new()
        $target = [IO.WindowsRuntimeStreamExtensions]::AsRandomAccessStream($bitmapStream)
        $actionAsTask.Invoke($null, @($page.RenderToStreamAsync($target, $options))).GetAwaiter().GetResult()
        $page.Dispose()
        $bitmapStream.Position = 0
    } else {
        $w = $job.media[0] * 100 / 25.4
        $h = $job.media[1] * 100 / 25.4
    }
    $image = [Drawing.Image]::FromStream($bitmapStream)
    try {
        $area = $event.PageSettings.PrintableArea
        if ($job.label) {
            $x = -$event.PageSettings.HardMarginX
            $y = -$event.PageSettings.HardMarginY
        } else {
            $fit = [Math]::Min($area.Width / $w, $area.Height / $h)
            $w *= $fit
            $h *= $fit
            $x = ($area.Width - $w) / 2
            $y = ($area.Height - $h) / 2
        }
        $event.Graphics.DrawImage($image, [Drawing.RectangleF]::new($x, $y, $w, $h))
        $script:pageNumber++
        $event.HasMorePages = $job.format -eq 'pdf' -and $script:pageNumber -lt $pdf.PageCount
    } finally {
        $image.Dispose()
        $bitmapStream.Dispose()
    }
})
try { $doc.Print() } finally { $doc.Dispose(); $source.Dispose() }

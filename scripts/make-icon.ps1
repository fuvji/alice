# Generate runtime/alice.ico from the same arc-and-dot mark used by the site.
# A small set of 32-bit DIB entries keeps the icon compact and compatible with
# the Windows/.NET icon decoders used by the shell.
$ErrorActionPreference = "Stop"
Add-Type -AssemblyName System.Drawing

$root = Split-Path -Parent $PSScriptRoot
$iconPath = Join-Path $root "runtime\alice.ico"
$previewPath = Join-Path $root "target\alice-icon-preview.png"
$sizes = @(16, 32, 48, 256)
$entries = @()

foreach ($size in $sizes) {
    $bmp = New-Object System.Drawing.Bitmap($size, $size, [System.Drawing.Imaging.PixelFormat]::Format32bppArgb)
    $g = [System.Drawing.Graphics]::FromImage($bmp)
    $g.SmoothingMode = [System.Drawing.Drawing2D.SmoothingMode]::AntiAlias
    $g.Clear([System.Drawing.Color]::Transparent)

    # A fully rounded dark disc with a quiet aurora edge.
    $rect = New-Object System.Drawing.Rectangle(0, 0, $size, $size)
    $bg = New-Object System.Drawing.Drawing2D.LinearGradientBrush(
        $rect,
        [System.Drawing.Color]::FromArgb(255, 22, 23, 28),
        [System.Drawing.Color]::FromArgb(255, 37, 44, 66),
        55.0
    )
    $g.FillEllipse($bg, $rect)
    $ring = New-Object System.Drawing.Pen([System.Drawing.Color]::FromArgb(190, 111, 124, 255), [Math]::Max(1.0, $size * 0.018))
    $inset = [Math]::Max(1.0, $size * 0.045)
    $g.DrawEllipse($ring, [int]$inset, [int]$inset, [int]($size - 2 * $inset), [int]($size - 2 * $inset))

    # Alice's mark: the open arc and satellite dot from the site logo.
    $scale = $size / 32.0 * 0.62
    $ox = ($size - 32.0 * $scale) / 2.0
    $oy = ($size - 32.0 * $scale) / 2.0
    $mark = New-Object System.Drawing.Drawing2D.GraphicsPath
    $mark.StartFigure()
    $mark.AddBezier(
        [single]($ox + 6.0 * $scale), [single]($oy + 25.0 * $scale),
        [single]($ox + 7.4 * $scale), [single]($oy + 15.6 * $scale),
        [single]($ox + 12.4 * $scale), [single]($oy + 10.0 * $scale),
        [single]($ox + 17.4 * $scale), [single]($oy + 10.0 * $scale)
    )
    $mark.AddBezier(
        [single]($ox + 17.4 * $scale), [single]($oy + 10.0 * $scale),
        [single]($ox + 20.8 * $scale), [single]($oy + 10.0 * $scale),
        [single]($ox + 22.8 * $scale), [single]($oy + 12.3 * $scale),
        [single]($ox + 22.8 * $scale), [single]($oy + 15.6 * $scale)
    )
    $mark.AddBezier(
        [single]($ox + 22.8 * $scale), [single]($oy + 15.6 * $scale),
        [single]($ox + 22.8 * $scale), [single]($oy + 20.4 * $scale),
        [single]($ox + 18.9 * $scale), [single]($oy + 24.6 * $scale),
        [single]($ox + 14.0 * $scale), [single]($oy + 24.6 * $scale)
    )
    $markPen = New-Object System.Drawing.Pen([System.Drawing.Color]::FromArgb(255, 244, 248, 255), [Math]::Max(1.1, 1.9 * $scale))
    $markPen.StartCap = [System.Drawing.Drawing2D.LineCap]::Round
    $markPen.EndCap = [System.Drawing.Drawing2D.LineCap]::Round
    $markPen.LineJoin = [System.Drawing.Drawing2D.LineJoin]::Round
    $g.DrawPath($markPen, $mark)
    $dotBrush = New-Object System.Drawing.SolidBrush([System.Drawing.Color]::FromArgb(255, 154, 164, 255))
    $dot = [Math]::Max(1.0, 1.9 * $scale)
    $g.FillEllipse($dotBrush, [single]($ox + 22.6 * $scale - $dot), [single]($oy + 9.2 * $scale - $dot), [single](2 * $dot), [single](2 * $dot))
    $g.Dispose()

    # Store a 32-bit DIB rather than PNG. Some Windows icon loaders (including
    # the .NET decoder used by the shell) reject PNG-only ICO files.
    $rect = New-Object System.Drawing.Rectangle(0, 0, $size, $size)
    $data = $bmp.LockBits($rect, [System.Drawing.Imaging.ImageLockMode]::ReadOnly, [System.Drawing.Imaging.PixelFormat]::Format32bppArgb)
    $stride = $data.Stride
    $raw = New-Object byte[] ($stride * $size)
    [System.Runtime.InteropServices.Marshal]::Copy($data.Scan0, $raw, 0, $raw.Length)
    $bmp.UnlockBits($data)
    $pixels = New-Object byte[] ($size * $size * 4)
    $p = 0
    for ($y = $size - 1; $y -ge 0; $y--) {
        [Array]::Copy($raw, $y * $stride, $pixels, $p, $size * 4)
        $p += $size * 4
    }
    $maskRow = [Math]::Ceiling($size / 32) * 4
    $mask = New-Object byte[] ($maskRow * $size)
    $ms = New-Object System.IO.MemoryStream
    $bw = New-Object System.IO.BinaryWriter($ms)
    $bw.Write([UInt32]40)
    $bw.Write([Int32]$size)
    $bw.Write([Int32]($size * 2))
    $bw.Write([UInt16]1)
    $bw.Write([UInt16]32)
    $bw.Write([UInt32]0)
    $bw.Write([UInt32]($size * $size * 4))
    $bw.Write([Int32]0)
    $bw.Write([Int32]0)
    $bw.Write([UInt32]0)
    $bw.Write([UInt32]0)
    $bw.Write($pixels)
    $bw.Write($mask)
    $bw.Flush()
    $entries += ,@($size, $ms.ToArray())
    $bw.Dispose()
    $ms.Dispose()
    $bmp.Dispose()
    $bg.Dispose()
    $ring.Dispose()
    $mark.Dispose()
    $markPen.Dispose()
    $dotBrush.Dispose()
}

$fs = [System.IO.File]::Create($iconPath)
$bw = New-Object System.IO.BinaryWriter($fs)
$bw.Write([UInt16]0)
$bw.Write([UInt16]1)
$bw.Write([UInt16]$entries.Count)
$offset = 6 + 16 * $entries.Count
foreach ($entry in $entries) {
    $size = [int]$entry[0]
    $bytes = [byte[]]$entry[1]
    $bw.Write([byte]$(if ($size -ge 256) { 0 } else { $size }))
    $bw.Write([byte]$(if ($size -ge 256) { 0 } else { $size }))
    $bw.Write([byte]0)
    $bw.Write([byte]0)
    $bw.Write([UInt16]1)
    $bw.Write([UInt16]32)
    $bw.Write([UInt32]$bytes.Length)
    $bw.Write([UInt32]$offset)
    $offset += $bytes.Length
}
foreach ($entry in $entries) {
    $bw.Write([byte[]]$entry[1])
}
$bw.Flush()
$bw.Close()
$fs.Close()

# Decode the result with the same .NET icon loader the shell uses, and write a
# preview for a human to inspect.
New-Item -ItemType Directory -Force (Split-Path -Parent $previewPath) | Out-Null
$icon = New-Object System.Drawing.Icon($iconPath, 256, 256)
$preview = $icon.ToBitmap()
$preview.Save($previewPath, [System.Drawing.Imaging.ImageFormat]::Png)
Write-Output ("icon entries=" + $entries.Count + " bytes=" + (Get-Item $iconPath).Length + " preview=" + $previewPath)
$preview.Dispose()
$icon.Dispose()

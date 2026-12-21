# Generate runtime/alice.ico from the arc-and-dot mark used across Alice.
#
# The mark has no plate, disc or background: every pixel outside the stroke is
# transparent. A soft dark under-stroke keeps it legible on light taskbars, and
# the mark itself runs from white to iris so it reads on dark ones too.
$ErrorActionPreference = "Stop"
Add-Type -AssemblyName System.Drawing

$root = Split-Path -Parent $PSScriptRoot
$iconPath = Join-Path $root "runtime\alice.ico"
$previewPath = Join-Path $root "target\alice-icon-preview.png"
$sizes = @(16, 20, 24, 32, 40, 48, 64, 128, 256)
$entries = @()

foreach ($size in $sizes) {
    $bmp = New-Object System.Drawing.Bitmap($size, $size, [System.Drawing.Imaging.PixelFormat]::Format32bppArgb)
    $g = [System.Drawing.Graphics]::FromImage($bmp)
    $g.SmoothingMode = [System.Drawing.Drawing2D.SmoothingMode]::AntiAlias
    $g.PixelOffsetMode = [System.Drawing.Drawing2D.PixelOffsetMode]::HighQuality
    $g.Clear([System.Drawing.Color]::Transparent)

    # The 32-unit artwork is centred with a little optical padding.
    $scale = $size / 32.0 * 0.78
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

    $stroke = [Math]::Max(1.35, 1.95 * $scale)
    $halo = New-Object System.Drawing.Pen([System.Drawing.Color]::FromArgb(90, 8, 10, 18), ($stroke + [Math]::Max(1.0, 0.9 * $scale)))
    $halo.StartCap = [System.Drawing.Drawing2D.LineCap]::Round
    $halo.EndCap = [System.Drawing.Drawing2D.LineCap]::Round
    $halo.LineJoin = [System.Drawing.Drawing2D.LineJoin]::Round
    $g.DrawPath($halo, $mark)

    $bounds = New-Object System.Drawing.Rectangle(0, 0, $size, $size)
    $gradient = New-Object System.Drawing.Drawing2D.LinearGradientBrush(
        $bounds,
        [System.Drawing.Color]::FromArgb(255, 255, 255, 255),
        [System.Drawing.Color]::FromArgb(255, 138, 150, 255),
        48.0
    )
    $pen = New-Object System.Drawing.Pen($gradient, $stroke)
    $pen.StartCap = [System.Drawing.Drawing2D.LineCap]::Round
    $pen.EndCap = [System.Drawing.Drawing2D.LineCap]::Round
    $pen.LineJoin = [System.Drawing.Drawing2D.LineJoin]::Round
    $g.DrawPath($pen, $mark)

    $dot = [Math]::Max(1.15, 2.1 * $scale)
    $dotBrush = New-Object System.Drawing.SolidBrush([System.Drawing.Color]::FromArgb(255, 170, 180, 255))
    $g.FillEllipse($dotBrush, [single]($ox + 22.6 * $scale - $dot), [single]($oy + 9.2 * $scale - $dot), [single](2 * $dot), [single](2 * $dot))
    $g.Dispose()

    # Store 32-bit DIB entries rather than PNG. Some Windows icon loaders
    # (including the .NET decoder used by the shell) reject PNG-only ICO files.
    $rect = New-Object System.Drawing.Rectangle(0, 0, $size, $size)
    $data = $bmp.LockBits($rect, [System.Drawing.Imaging.ImageLockMode]::ReadOnly, [System.Drawing.Imaging.PixelFormat]::Format32bppArgb)
    $stride = $data.Stride
    $raw = New-Object byte[] ($stride * $size)
    [System.Runtime.InteropServices.Marshal]::Copy($data.Scan0, $raw, 0, $raw.Length)
    $bmp.UnlockBits($data)

    if ($size -eq 256) {
        # The 256 px frame is stored as PNG (supported since Windows Vista),
        # while the smaller frames stay 32-bit DIB for older icon decoders.
        # This keeps the ICO near 140 KB instead of 381 KB.
        $png = New-Object System.IO.MemoryStream
        $bmp.Save($png, [System.Drawing.Imaging.ImageFormat]::Png)
        $entries += ,@($size, $png.ToArray())
        $png.Dispose()
        $bmp.Dispose()
        $halo.Dispose()
        $mark.Dispose()
        $gradient.Dispose()
        $pen.Dispose()
        $dotBrush.Dispose()
        continue
    }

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
    $halo.Dispose()
    $mark.Dispose()
    $gradient.Dispose()
    $pen.Dispose()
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

# Decode the PNG frame for a 256 px preview and check the .NET icon loader
# accepts the mixed DIB + PNG file at a small size.
New-Item -ItemType Directory -Force (Split-Path -Parent $previewPath) | Out-Null
$pngFrame = $entries | Where-Object { $_[0] -eq 256 } | Select-Object -First 1
$pngStream = New-Object System.IO.MemoryStream(,[byte[]]$pngFrame[1])
$preview = New-Object System.Drawing.Bitmap($pngStream)
$preview.Save($previewPath, [System.Drawing.Imaging.ImageFormat]::Png)
$icon = New-Object System.Drawing.Icon($iconPath, 32, 32)
Write-Output ("icon entries=" + $entries.Count + " bytes=" + (Get-Item $iconPath).Length + " preview=" + $preview.Width + "x" + $preview.Height + " loader=" + $icon.Width + "x" + $icon.Height)
$preview.Dispose()
$icon.Dispose()
$pngStream.Dispose()

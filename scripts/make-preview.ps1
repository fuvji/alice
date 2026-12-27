# Compose the 1200 x 630 social preview card (site/preview.png) from
# site/previews/browsing.png, the Alice palette and the developer pictures in
# site/team/ (fuvji.jpg and the @epufk monogram drawn with GDI+). GDI+ only, no
# dependencies. Run scripts/capture-previews.ps1 first. Needs Windows PowerShell
# and the Segoe UI Variable fonts that ship with Windows 11.
$ErrorActionPreference = "Stop"
Add-Type -AssemblyName System.Drawing

$root = Split-Path -Parent $PSScriptRoot
$shot = Join-Path $root "site\previews\browsing.png"
$out = Join-Path $root "site\preview.png"
if (-not (Test-Path -LiteralPath $shot)) {
    throw "missing $shot; run scripts/capture-previews.ps1 first"
}

$W = 1200
$H = 630
function Color([string]$Hex) { return [System.Drawing.ColorTranslator]::FromHtml($Hex) }
$ink = Color "#f3f5f9"
$ink2 = Color "#b2b8c7"
$ink3 = Color "#7c8394"
$accent = Color "#aab3ff"
$accentStrong = Color "#8b96ff"
$mint = Color "#7de0c0"
$dark = Color "#0b0c10"
$dot = [string][char]0xB7

function Add-Glow([System.Drawing.Graphics]$G, [single]$Cx, [single]$Cy, [single]$Rx, [single]$Ry, [string]$Hex, [int]$Alpha) {
    $path = New-Object System.Drawing.Drawing2D.GraphicsPath
    $path.AddEllipse($Cx - $Rx, $Cy - $Ry, $Rx * 2, $Ry * 2)
    $brush = New-Object System.Drawing.Drawing2D.PathGradientBrush($path)
    $c = Color $Hex
    $brush.CenterColor = [System.Drawing.Color]::FromArgb($Alpha, $c)
    $brush.SurroundColors = [System.Drawing.Color[]]@([System.Drawing.Color]::FromArgb(0, $c))
    $G.FillPath($brush, $path)
    $brush.Dispose()
    $path.Dispose()
}

function Round-Path([single]$X, [single]$Y, [single]$W, [single]$H, [single]$R) {
    $p = New-Object System.Drawing.Drawing2D.GraphicsPath
    $d = $R * 2
    $p.AddArc($X, $Y, $d, $d, 180, 90)
    $p.AddArc($X + $W - $d, $Y, $d, $d, 270, 90)
    $p.AddArc($X + $W - $d, $Y + $H - $d, $d, $d, 0, 90)
    $p.AddArc($X, $Y + $H - $d, $d, $d, 90, 90)
    $p.CloseFigure()
    return $p
}

function New-Light([single]$Size, [string]$Family) {
    try {
        return New-Object System.Drawing.Font($Family, $Size, [System.Drawing.FontStyle]::Regular, [System.Drawing.GraphicsUnit]::Pixel)
    } catch {
        return New-Object System.Drawing.Font("Segoe UI", $Size, [System.Drawing.FontStyle]::Regular, [System.Drawing.GraphicsUnit]::Pixel)
    }
}

# Round developer pictures: the real fuvji.jpg and a GDI+ copy of epufk.svg
# (gradient disc, thin "e" ring and bar, mint dot).
function Draw-Pfp([System.Drawing.Graphics]$G, [string]$Path, [single]$X, [single]$Y, [single]$D) {
    $clip = Round-Path $X $Y $D $D ($D / 2)
    $state = $G.Save()
    $G.SetClip($clip)
    $img = [System.Drawing.Image]::FromFile($Path)
    $side = [Math]::Min($img.Width, $img.Height)
    $sx = ($img.Width - $side) / 2
    $sy = ($img.Height - $side) / 2
    $dest = New-Object System.Drawing.RectangleF($X, $Y, $D, $D)
    $src = New-Object System.Drawing.RectangleF([single]$sx, [single]$sy, [single]$side, [single]$side)
    $G.DrawImage($img, $dest, $src, [System.Drawing.GraphicsUnit]::Pixel)
    $img.Dispose()
    $G.Restore($state)
    $clip.Dispose()
}

function Draw-Epufk([System.Drawing.Graphics]$G, [single]$X, [single]$Y, [single]$D) {
    $s = $D / 96.0
    $clip = Round-Path $X $Y $D $D ($D / 2)
    $state = $G.Save()
    $G.SetClip($clip)
    $rect = New-Object System.Drawing.RectangleF($X, $Y, $D, $D)
    $bg = New-Object System.Drawing.Drawing2D.LinearGradientBrush($rect, (Color "#2b3566"), (Color "#0d0f17"), 55.0)
    $G.FillRectangle($bg, $X, $Y, $D, $D)
    $bg.Dispose()
    $pen = New-Object System.Drawing.Pen((Color "#aab3ff"), [single](3.2 * $s))
    $pen.StartCap = [System.Drawing.Drawing2D.LineCap]::Round
    $pen.EndCap = [System.Drawing.Drawing2D.LineCap]::Round
    $cx = $X + 48 * $s
    $cy = $Y + 48 * $s
    $r = 18.5 * $s
    $G.DrawEllipse($pen, [single]($cx - $r), [single]($cy - $r), [single]($r * 2), [single]($r * 2))
    $G.DrawLine($pen, [single]$cx, [single]$cy, [single]($cx + $r), [single]$cy)
    $pen.Dispose()
    $dotBrush = New-Object System.Drawing.SolidBrush((Color "#7de0c0"))
    $dr = 4.2 * $s
    $G.FillEllipse($dotBrush, [single]($X + 76 * $s - $dr), [single]($Y + 74 * $s - $dr), [single]($dr * 2), [single]($dr * 2))
    $dotBrush.Dispose()
    $G.Restore($state)
    $clip.Dispose()
}

$display = "Segoe UI Variable Display Light"
$text = "Segoe UI Variable Text Light"

$bmp = New-Object System.Drawing.Bitmap($W, $H, [System.Drawing.Imaging.PixelFormat]::Format24bppRgb)
$g = [System.Drawing.Graphics]::FromImage($bmp)
$g.SmoothingMode = [System.Drawing.Drawing2D.SmoothingMode]::AntiAlias
$g.InterpolationMode = [System.Drawing.Drawing2D.InterpolationMode]::HighQualityBicubic
$g.PixelOffsetMode = [System.Drawing.Drawing2D.PixelOffsetMode]::HighQuality
$g.TextRenderingHint = [System.Drawing.Text.TextRenderingHint]::AntiAliasGridFit

# Background and soft aurora glow.
$back = New-Object System.Drawing.SolidBrush($dark)
$g.FillRectangle($back, 0, 0, $W, $H)
Add-Glow $g 520 -90 780 430 "#4c5cff" 60
Add-Glow $g 980 600 520 330 "#6f5cff" 34
Add-Glow $g 870 330 380 280 "#5563ff" 46

# Alice mark and wordmark.
$state = $g.Save()
$g.TranslateTransform(62, 48); $g.ScaleTransform(1.45, 1.45); $g.TranslateTransform(-4, -6)
$mark = New-Object System.Drawing.Drawing2D.GraphicsPath
$mark.AddBezier(6, 25, 7.4, 15.6, 12.4, 10, 17.4, 10)
$mark.AddBezier(17.4, 10, 20.8, 10, 22.8, 12.3, 22.8, 15.6)
$mark.AddBezier(22.8, 15.6, 22.8, 20.4, 18.9, 24.6, 14, 24.6)
$markPen = New-Object System.Drawing.Pen($accent, 1.85)
$markPen.StartCap = [System.Drawing.Drawing2D.LineCap]::Round
$markPen.EndCap = [System.Drawing.Drawing2D.LineCap]::Round
$markPen.LineJoin = [System.Drawing.Drawing2D.LineJoin]::Round
$g.DrawPath($markPen, $mark)
$markBrush = New-Object System.Drawing.SolidBrush($accent)
$g.FillEllipse($markBrush, 22.6 - 1.9, 9.2 - 1.9, 3.8, 3.8)
$g.Restore($state)

$typo = [System.Drawing.StringFormat]::GenericTypographic.Clone()
$typo.FormatFlags = $typo.FormatFlags -bor [System.Drawing.StringFormatFlags]::MeasureTrailingSpaces
$wordFont = New-Light 27 $text
$g.DrawString("Alice", $wordFont, (New-Object System.Drawing.SolidBrush($ink)), 100, 50, $typo)

# Eyebrow pill with tracked capitals.
$eyeFont = New-Light 11.5 $text
$eyeText = ("RUST ENGINE " + $dot + " ZERO TELEMETRY")
$eyeBrush = New-Object System.Drawing.SolidBrush($ink2)
$eyeWidth = 0
foreach ($ch in $eyeText.ToCharArray()) {
    $eyeWidth += $g.MeasureString([string]$ch, $eyeFont, 1000, $typo).Width + 1.9
}
$pillW = $eyeWidth + 34
$pill = Round-Path 64 104 $pillW 34 17
$pillFill = New-Object System.Drawing.SolidBrush([System.Drawing.Color]::FromArgb(16, 255, 255, 255))
$pillPen = New-Object System.Drawing.Pen([System.Drawing.Color]::FromArgb(24, 255, 255, 255), 1)
$g.FillPath($pillFill, $pill)
$g.DrawPath($pillPen, $pill)
$ledBrush = New-Object System.Drawing.SolidBrush($accentStrong)
$g.FillEllipse($ledBrush, 78, 117.5, 6, 6)
$ex = 93.0
foreach ($ch in $eyeText.ToCharArray()) {
    $s = [string]$ch
    $g.DrawString($s, $eyeFont, $eyeBrush, [single]$ex, 113, $typo)
    $ex += $g.MeasureString($s, $eyeFont, 1000, $typo).Width + 1.9
}

# Headline.
$headFont = New-Light 60 $display
$headBrush = New-Object System.Drawing.SolidBrush($ink)
$accentBrush = New-Object System.Drawing.SolidBrush($accent)
$headY = 164
$g.DrawString("Nothing between", $headFont, $headBrush, 62, $headY, $typo)
$lead = "you and "
$wLead = $g.MeasureString($lead, $headFont, 2000, $typo).Width
$g.DrawString($lead, $headFont, $headBrush, 62, $headY + 68, $typo)
$g.DrawString("the page.", $headFont, $accentBrush, [single](62 + $wLead), $headY + 68, $typo)

# Copy.
$bodyFont = New-Light 18.5 $text
$bodyBrush = New-Object System.Drawing.SolidBrush($ink2)
$lineY = 330
foreach ($line in @("A fast, private browser for Windows, macOS and Linux.", "102,725 ad and tracker hosts refused before a socket opens.", "No history. No telemetry.")) {
    $g.DrawString($line, $bodyFont, $bodyBrush, 64, [single]$lineY, $typo)
    $lineY += 28
}

# Stat chips.
$chipFont = New-Light 12.5 $text
$chipBrush = New-Object System.Drawing.SolidBrush($ink2)
$cx = 64.0
foreach ($chip in @("102,725 hosts refused", "86 tracking parameters stripped", "0 telemetry")) {
    $cw = $g.MeasureString($chip, $chipFont, 1000, $typo).Width + 26
    $cp = Round-Path ([single]$cx) 440 ([single]$cw) 30 15
    $g.FillPath($pillFill, $cp)
    $g.DrawPath($pillPen, $cp)
    $g.DrawString($chip, $chipFont, $chipBrush, [single]($cx + 13), 448, $typo)
    $cp.Dispose()
    $cx += $cw + 8
}

# Download button: the link preview should invite a click.
$smallBrush = New-Object System.Drawing.SolidBrush($ink3)
$ctaFont = New-Light 19 $text
$ctaText = "Download Alice"
$ctaW = $g.MeasureString($ctaText, $ctaFont, 1000, $typo).Width
$ctaH = $g.MeasureString($ctaText, $ctaFont, 1000, $typo).Height
$btnX = 64.0
$btnY = 490.0
$btnH = 48.0
$btnW = $ctaW + 24 + 30 + 24
$btn = Round-Path ([single]$btnX) ([single]$btnY) ([single]$btnW) ([single]$btnH) 24
$btnBrush = New-Object System.Drawing.SolidBrush($accentStrong)
$g.FillPath($btnBrush, $btn)
$darkBrush = New-Object System.Drawing.SolidBrush($dark)
$g.DrawString($ctaText, $ctaFont, $darkBrush, [single]($btnX + 24), [single]($btnY + ($btnH - $ctaH) / 2), $typo)
$arrowX = $btnX + 24 + $ctaW + 20
$arrowPen = New-Object System.Drawing.Pen($dark, 2.2)
$arrowPen.StartCap = [System.Drawing.Drawing2D.LineCap]::Round
$arrowPen.EndCap = [System.Drawing.Drawing2D.LineCap]::Round
$arrowPen.LineJoin = [System.Drawing.Drawing2D.LineJoin]::Round
$g.DrawLine($arrowPen, [single]$arrowX, [single]($btnY + 15), [single]$arrowX, [single]($btnY + 32))
$g.DrawLine($arrowPen, [single]($arrowX - 6), [single]($btnY + 26), [single]$arrowX, [single]($btnY + 32))
$g.DrawLine($arrowPen, [single]($arrowX + 6), [single]($btnY + 26), [single]$arrowX, [single]($btnY + 32))
$btn.Dispose()

# Address and platforms beside the button.
$urlFont = New-Light 15.5 $text
$urlBrush = New-Object System.Drawing.SolidBrush($ink)
$urlX = [single]($btnX + $btnW + 22)
$g.DrawString("fuvji.github.io/alice", $urlFont, $urlBrush, $urlX, 491, $typo)
$subFont = New-Light 12 $text
$g.DrawString(("Free " + $dot + " Windows, macOS and Linux"), $subFont, $smallBrush, $urlX, 518, $typo)

# Developer row under the button: both profile pictures, names and a line.
$fuvji = Join-Path $root "site\team\fuvji.jpg"
if (-not (Test-Path -LiteralPath $fuvji)) {
    throw "missing $fuvji; the site/team pictures are required"
}
$avX = 64.0
$avY = 560.0
$avD = 38.0
$avGap = 8.0
$ring = New-Object System.Drawing.Pen((Color "#4a568c"), 1.4)
$ringBrush = New-Object System.Drawing.SolidBrush($dark)
$g.FillEllipse($ringBrush, [single]($avX - 2.5), [single]($avY - 2.5), [single]($avD + 5), [single]($avD + 5))
$g.FillEllipse($ringBrush, [single]($avX + $avD + $avGap - 2.5), [single]($avY - 2.5), [single]($avD + 5), [single]($avD + 5))
Draw-Pfp $g $fuvji $avX $avY $avD
Draw-Epufk $g ($avX + $avD + $avGap) $avY $avD
$g.DrawEllipse($ring, [single]($avX - 2.5), [single]($avY - 2.5), [single]($avD + 5), [single]($avD + 5))
$g.DrawEllipse($ring, [single]($avX + $avD + $avGap - 2.5), [single]($avY - 2.5), [single]($avD + 5), [single]($avD + 5))
$teamFont = New-Light 14.5 $text
$teamY = [single]($avY + 8)
$tx = [single]($avX + 2 * $avD + $avGap + 14)
$p1 = "Built by "
$p2 = "fuvji & @epufk"
$p3 = (" " + $dot + " two developers, one quiet browser")
$g.DrawString($p1, $teamFont, (New-Object System.Drawing.SolidBrush($ink2)), $tx, $teamY, $typo)
$w1 = $g.MeasureString($p1, $teamFont, 2000, $typo).Width
$g.DrawString($p2, $teamFont, (New-Object System.Drawing.SolidBrush($ink)), [single]($tx + $w1), $teamY, $typo)
$w2 = $g.MeasureString($p2, $teamFont, 2000, $typo).Width
$g.DrawString($p3, $teamFont, (New-Object System.Drawing.SolidBrush($ink3)), [single]($tx + $w1 + $w2), $teamY, $typo)

# Screenshot card with shadow and rounded clip.
$img = [System.Drawing.Image]::FromFile($shot)
$cardX = 556
$cardY = 128
$cardW = 608
$cardH = 380
$shadowWide = Round-Path ($cardX - 8) ($cardY + 20) ($cardW + 16) ($cardH + 4) 30
$g.FillPath((New-Object System.Drawing.SolidBrush([System.Drawing.Color]::FromArgb(34, 0, 0, 0))), $shadowWide)
$shadowCore = Round-Path $cardX ($cardY + 12) $cardW $cardH 24
$g.FillPath((New-Object System.Drawing.SolidBrush([System.Drawing.Color]::FromArgb(86, 0, 0, 0))), $shadowCore)
$card = Round-Path $cardX $cardY $cardW $cardH 22
$g.SetClip($card)
$g.DrawImage($img, $cardX, $cardY, $cardW, $cardH)
$g.ResetClip()
$img.Dispose()
$edge = New-Object System.Drawing.Pen([System.Drawing.Color]::FromArgb(40, 255, 255, 255), 1.2)
$g.DrawPath($edge, $card)
$edgeSoft = New-Object System.Drawing.Pen([System.Drawing.Color]::FromArgb(16, 255, 255, 255), 1.0)
$g.DrawPath($edgeSoft, $shadowCore)

$bmp.Save($out, [System.Drawing.Imaging.ImageFormat]::Png)
$g.Dispose()
$bmp.Dispose()
Write-Output ("saved preview.png ({0}x{1}, {2} bytes)" -f $W, $H, (Get-Item -LiteralPath $out).Length)

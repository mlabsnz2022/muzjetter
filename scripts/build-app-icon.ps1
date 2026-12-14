$ErrorActionPreference = "Stop"

Add-Type -AssemblyName System.Drawing

$repoRoot = Split-Path -Parent $PSScriptRoot
$srcPng = Join-Path $repoRoot "docs\prep-app-icon.png"
$outIco = Join-Path $repoRoot "docs\prep-app-icon.ico"
$outPng256 = Join-Path $repoRoot "crates\muz-gui\assets\prep-icon-256.png"

if (-not (Test-Path $srcPng)) {
    throw "Source PNG not found at $srcPng"
}

$outAssetDir = Split-Path -Parent $outPng256
if (-not (Test-Path $outAssetDir)) {
    New-Item -ItemType Directory -Force -Path $outAssetDir | Out-Null
}

function New-RoundedRectPath {
    param([float]$X, [float]$Y, [float]$W, [float]$H, [float]$Radius)
    $path = New-Object System.Drawing.Drawing2D.GraphicsPath
    $d = $Radius * 2.0
    $path.AddArc($X, $Y, $d, $d, 180, 90)
    $path.AddArc($X + $W - $d, $Y, $d, $d, 270, 90)
    $path.AddArc($X + $W - $d, $Y + $H - $d, $d, $d, 0, 90)
    $path.AddArc($X, $Y + $H - $d, $d, $d, 90, 90)
    $path.CloseFigure()
    return $path
}

function Render-IconBitmap {
    param([System.Drawing.Image]$SourceImage, [int]$Size)

    $bmp = New-Object System.Drawing.Bitmap($Size, $Size, [System.Drawing.Imaging.PixelFormat]::Format32bppArgb)
    $g = [System.Drawing.Graphics]::FromImage($bmp)
    $g.SmoothingMode = [System.Drawing.Drawing2D.SmoothingMode]::AntiAlias
    $g.InterpolationMode = [System.Drawing.Drawing2D.InterpolationMode]::HighQualityBicubic
    $g.PixelOffsetMode = [System.Drawing.Drawing2D.PixelOffsetMode]::HighQuality
    $g.CompositingQuality = [System.Drawing.Drawing2D.CompositingQuality]::HighQuality
    $g.Clear([System.Drawing.Color]::Transparent)

    $pad = [Math]::Max(1.0, $Size * 0.03)
    $boxSize = $Size - ($pad * 2.0)
    $radius = $boxSize * 0.22
    $path = New-RoundedRectPath -X $pad -Y $pad -W $boxSize -H $boxSize -Radius $radius

    # Studio Midnight backdrop (#11141B) with subtle slate border (#28344B)
    $bgBrush = New-Object System.Drawing.SolidBrush([System.Drawing.Color]::FromArgb(255, 17, 20, 27))
    $g.FillPath($bgBrush, $path)

    $borderWidth = [Math]::Max(1.0, $Size * 0.02)
    $borderPen = New-Object System.Drawing.Pen([System.Drawing.Color]::FromArgb(230, 42, 54, 78), $borderWidth)
    $g.DrawPath($borderPen, $path)

    # Fit source artwork proportionally with comfortable inner margin
    $maxInner = $boxSize * 0.76
    $scale = [Math]::Min($maxInner / [float]$SourceImage.Width, $maxInner / [float]$SourceImage.Height)
    $drawW = $SourceImage.Width * $scale
    $drawH = $SourceImage.Height * $scale
    $drawX = ($Size - $drawW) / 2.0
    $drawY = ($Size - $drawH) / 2.0
    $g.DrawImage($SourceImage, [float]$drawX, [float]$drawY, [float]$drawW, [float]$drawH)

    $borderPen.Dispose()
    $bgBrush.Dispose()
    $path.Dispose()
    $g.Dispose()
    return $bmp
}

function Convert-BitmapToDib32 {
    param([System.Drawing.Bitmap]$Bitmap)
    $w = $Bitmap.Width
    $h = $Bitmap.Height

    $ms = New-Object System.IO.MemoryStream
    $bw = New-Object System.IO.BinaryWriter($ms)

    # BITMAPINFOHEADER (40 bytes); biHeight is 2*h (XOR + AND masks)
    $bw.Write([uint32]40)
    $bw.Write([int32]$w)
    $bw.Write([int32]($h * 2))
    $bw.Write([uint16]1)
    $bw.Write([uint16]32)
    $bw.Write([uint32]0) # BI_RGB
    $bw.Write([uint32]0)
    $bw.Write([int32]0)
    $bw.Write([int32]0)
    $bw.Write([uint32]0)
    $bw.Write([uint32]0)

    # Pixel data bottom-up BGRA
    for ($y = $h - 1; $y -ge 0; $y--) {
        for ($x = 0; $x -lt $w; $x++) {
            $c = $Bitmap.GetPixel($x, $y)
            $bw.Write([byte]$c.B)
            $bw.Write([byte]$c.G)
            $bw.Write([byte]$c.R)
            $bw.Write([byte]$c.A)
        }
    }

    # 1bpp AND mask bottom-up (padded to 4-byte rows; alpha handles transparency)
    $rowBytes = [int]([Math]::Ceiling($w / 32.0) * 4)
    $maskRow = New-Object byte[] $rowBytes
    for ($y = $h - 1; $y -ge 0; $y--) {
        [Array]::Clear($maskRow, 0, $rowBytes)
        for ($x = 0; $x -lt $w; $x++) {
            $c = $Bitmap.GetPixel($x, $y)
            if ($c.A -eq 0) {
                $byteIdx = [int][Math]::Floor($x / 8.0)
                $bit = 7 - ($x % 8)
                $maskRow[$byteIdx] = $maskRow[$byteIdx] -bor (1 -shl $bit)
            }
        }
        $bw.Write($maskRow)
    }

    $bw.Flush()
    $bytes = $ms.ToArray()
    $bw.Dispose()
    $ms.Dispose()
    return ,$bytes
}

$src = [System.Drawing.Image]::FromFile($srcPng)
try {
    $sizes = @(16, 32, 48, 64, 128, 256)
    $frames = @()

    foreach ($sz in $sizes) {
        $bmp = Render-IconBitmap -SourceImage $src -Size $sz
        try {
            if ($sz -eq 256) {
                $bmp.Save($outPng256, [System.Drawing.Imaging.ImageFormat]::Png)
                $pngMs = New-Object System.IO.MemoryStream
                $bmp.Save($pngMs, [System.Drawing.Imaging.ImageFormat]::Png)
                $data = $pngMs.ToArray()
                $pngMs.Dispose()
            } else {
                $data = Convert-BitmapToDib32 -Bitmap $bmp
            }
            $frames += [PSCustomObject]@{
                Size = $sz
                Data = $data
            }
        } finally {
            $bmp.Dispose()
        }
    }

    # Write ICONDIR + ICONDIRENTRY[] + image payloads
    $fs = [System.IO.File]::Open($outIco, [System.IO.FileMode]::Create, [System.IO.FileAccess]::Write)
    $bw = New-Object System.IO.BinaryWriter($fs)
    try {
        $bw.Write([uint16]0)             # idReserved
        $bw.Write([uint16]1)             # idType = 1 (Icon)
        $bw.Write([uint16]$frames.Count) # idCount

        $offset = 6 + (16 * $frames.Count)
        foreach ($f in $frames) {
            $dimByte = if ($f.Size -ge 256) { [byte]0 } else { [byte]$f.Size }
            $bw.Write($dimByte)                 # bWidth
            $bw.Write($dimByte)                 # bHeight
            $bw.Write([byte]0)                  # bColorCount
            $bw.Write([byte]0)                  # bReserved
            $bw.Write([uint16]1)                # wPlanes
            $bw.Write([uint16]32)               # wBitCount
            $bw.Write([uint32]$f.Data.Length)   # dwBytesInRes
            $bw.Write([uint32]$offset)          # dwImageOffset
            $offset += $f.Data.Length
        }
        foreach ($f in $frames) {
            $raw = [byte[]]$f.Data
            $bw.Write($raw, 0, $raw.Length)
        }
    } finally {
        $bw.Dispose()
        $fs.Dispose()
    }

    Write-Host "Generated $outPng256 ($([Math]::Round((Get-Item $outPng256).Length / 1024.0, 1)) KB)"
    Write-Host "Generated $outIco ($([Math]::Round((Get-Item $outIco).Length / 1024.0, 1)) KB, $($frames.Count) sizes)"
} finally {
    $src.Dispose()
}

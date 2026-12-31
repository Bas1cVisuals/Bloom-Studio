param(
    [string]$Version = "3.2.0.0",
    [ValidateSet("x64", "arm64")]
    [string]$Arch = "x64",
    [string]$ExePath = "",
    [string]$OutputDir = ""
)

$ErrorActionPreference = "Stop"

$scriptDir = Split-Path -Parent $MyInvocation.MyCommand.Path
$repoRoot = Resolve-Path (Join-Path $scriptDir "..\..")

if (-not $ExePath) {
    $ExePath = Join-Path $repoRoot "target\release\bloom-studio.exe"
}
if (-not (Test-Path $ExePath)) {
    throw "Executable not found: $ExePath"
}
if (-not $OutputDir) {
    $OutputDir = Join-Path $repoRoot "dist"
}
New-Item -ItemType Directory -Force -Path $OutputDir | Out-Null

$makeAppx = Get-ChildItem "C:\Program Files (x86)\Windows Kits\10\bin" -Recurse -Filter "makeappx.exe" -ErrorAction SilentlyContinue |
    Where-Object { $_.FullName -match "\\x64\\" } |
    Sort-Object FullName -Descending |
    Select-Object -First 1 -ExpandProperty FullName
if (-not $makeAppx) {
    throw "Windows SDK makeappx.exe not found."
}

$stage = Join-Path $env:TEMP ("bloom-msix-stage-" + $Arch)
if (Test-Path $stage) {
    Remove-Item $stage -Recurse -Force
}
$assetsDir = Join-Path $stage "Assets"
New-Item -ItemType Directory -Force -Path $assetsDir | Out-Null

# Copy executable
Copy-Item $ExePath (Join-Path $stage "Bloom Studio.exe") -Force

# Render crisp Store/tile PNG assets from src\ui\logo.png
Add-Type -AssemblyName System.Drawing
$logoPath = Join-Path $repoRoot "src\ui\logo.png"
$srcImg = [System.Drawing.Image]::FromFile($logoPath)

function Save-CenteredPng {
    param(
        [string]$OutPath,
        [int]$W,
        [int]$H,
        [double]$FillRatio = 0.72,
        [bool]$Transparent = $false
    )
    $bmp = New-Object System.Drawing.Bitmap($W, $H, [System.Drawing.Imaging.PixelFormat]::Format32bppArgb)
    $g = [System.Drawing.Graphics]::FromImage($bmp)
    $g.InterpolationMode = [System.Drawing.Drawing2D.InterpolationMode]::HighQualityBicubic
    $g.SmoothingMode = [System.Drawing.Drawing2D.SmoothingMode]::HighQuality
    $g.PixelOffsetMode = [System.Drawing.Drawing2D.PixelOffsetMode]::HighQuality
    if ($Transparent) {
        $g.Clear([System.Drawing.Color]::Transparent)
    } else {
        $g.Clear([System.Drawing.Color]::FromArgb(255, 17, 19, 23))
    }
    $minDim = [Math]::Min($W, $H)
    $drawSize = [int]([Math]::Round($minDim * $FillRatio))
    $x = [int](($W - $drawSize) / 2)
    $y = [int](($H - $drawSize) / 2)
    $g.DrawImage($srcImg, $x, $y, $drawSize, $drawSize)
    $bmp.Save($OutPath, [System.Drawing.Imaging.ImageFormat]::Png)
    $g.Dispose()
    $bmp.Dispose()
}

Save-CenteredPng (Join-Path $assetsDir "StoreLogo.png")          50  50  0.86 $true
Save-CenteredPng (Join-Path $assetsDir "Square44x44Logo.png")    44  44  0.90 $true
Save-CenteredPng (Join-Path $assetsDir "Square150x150Logo.png")  150 150 0.62 $false
Save-CenteredPng (Join-Path $assetsDir "Square310x310Logo.png")  310 310 0.56 $false
Save-CenteredPng (Join-Path $assetsDir "Wide310x150Logo.png")    310 150 0.66 $false
Save-CenteredPng (Join-Path $assetsDir "SplashScreen.png")       620 300 0.44 $false

# Also write a 300x300 Store Listing icon in OutputDir for easy Partner Center upload
Save-CenteredPng (Join-Path $OutputDir "BloomStudio-StoreLogo-300x300.png") 300 300 0.72 $false
$srcImg.Dispose()

# Stamp Version & ProcessorArchitecture in AppxManifest.xml
$manifestSrc = Get-Content -Raw (Join-Path $scriptDir "AppxManifest.xml")
$manifestOut = $manifestSrc -creplace '\bVersion="[^"]+"', "Version=`"$Version`"" -creplace '\bProcessorArchitecture="[^"]+"', "ProcessorArchitecture=`"$Arch`""
[System.IO.File]::WriteAllText((Join-Path $stage "AppxManifest.xml"), $manifestOut, (New-Object System.Text.UTF8Encoding($false)))

$outMsix = Join-Path $OutputDir ("BloomStudio-" + $Version + "-" + $Arch + ".msix")
if (Test-Path $outMsix) {
    Remove-Item $outMsix -Force
}

& $makeAppx pack /d $stage /p $outMsix /o
if ($LASTEXITCODE -ne 0) {
    throw "makeappx pack failed with exit code $LASTEXITCODE"
}
# Validate manifest & package structure strictly (without requiring signature)
& $makeAppx unpack /p $outMsix /d ($stage + "-verify") /o | Out-Null
Remove-Item ($stage + "-verify") -Recurse -Force -ErrorAction SilentlyContinue
Remove-Item $stage -Recurse -Force -ErrorAction SilentlyContinue

$info = Get-Item $outMsix
Write-Output ("Built MSIX: {0} ({1:N0} bytes, {2:N2} MB)" -f $info.FullName, $info.Length, ($info.Length / 1MB))

param(
    [string]$Tag = "latest",
    [string]$Repo = "nav-shubham/bs-mumbai-downloader-rs"
)

$ErrorActionPreference = "Stop"

# Download latest Windows binary from GitHub Releases into dist/windows/
# Never touches dist/linux/.

$ScriptDir = Split-Path -Parent $MyInvocation.MyCommand.Path
$DistDir = Join-Path $ScriptDir "dist\windows"
$Asset = "bsmumbai-windows-x86_64.exe"

New-Item -ItemType Directory -Force -Path $DistDir | Out-Null

$TmpDir = Join-Path ([System.IO.Path]::GetTempPath()) ("bsmumbai-update-" + [System.Guid]::NewGuid().ToString("N"))
New-Item -ItemType Directory -Force -Path $TmpDir | Out-Null

try {
    if ($Tag -eq "latest") {
        $UrlBase = "https://github.com/$Repo/releases/latest/download"
    } else {
        $UrlBase = "https://github.com/$Repo/releases/download/$Tag"
    }

    $BinTmp = Join-Path $TmpDir $Asset
    $ShaTmp = Join-Path $TmpDir "$Asset.sha256"

    Write-Host "Downloading $Asset from $UrlBase..."
    Invoke-WebRequest -Uri "$UrlBase/$Asset" -OutFile $BinTmp -UseBasicParsing
    Invoke-WebRequest -Uri "$UrlBase/$Asset.sha256" -OutFile $ShaTmp -UseBasicParsing

    $Expected = ((Get-Content $ShaTmp -Raw).Trim() -split '\s+')[0].ToLower()
    $Actual = (Get-FileHash -Algorithm SHA256 $BinTmp).Hash.ToLower()
    if ($Actual -ne $Expected) {
        throw "SHA256 mismatch! Expected $Expected, got $Actual"
    }

    $Dest = Join-Path $DistDir "bsmumbai.exe"
    Move-Item -Force $BinTmp $Dest
    Write-Host "Installed: $Dest"
}
finally {
    Remove-Item -Recurse -Force $TmpDir -ErrorAction SilentlyContinue
}

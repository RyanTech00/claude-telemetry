<#
.SYNOPSIS
Installs the cc-telemetry agent (one native program) for the current user.

.DESCRIPTION
Downloads cc-telemetry-<target>.exe and cc-telemetryw-<target>.exe from the
GitHub release (the latest one, or -Version), checks them against the
release's SHA256SUMS, puts them in ~\.claude-telemetry\bin as cc-telemetry.exe
and cc-telemetryw.exe, and adds that folder to the user PATH. No admin
rights needed, nothing outside the user profile is changed.

Settings can also come from the environment, for the one-line install:
CC_TELEMETRY_VERSION, CC_TELEMETRY_INSTALL_DIR. With CC_TELEMETRY_SETUP (the
setup code from Deploy in the dashboard) it also sets this computer up.

.PARAMETER Version
Release to install, e.g. 0.5.0. Default: the latest release.

.PARAMETER InstallDir
Where to put the program. Default: ~\.claude-telemetry\bin

.PARAMETER FromDir
Take the release files (the binaries and SHA256SUMS) from this local folder
instead of downloading them.

.PARAMETER NoModifyPath
Do not add the install folder to the user PATH.

.PARAMETER DryRun
Show what would be done, change nothing (same as -WhatIf). Downloads nothing;
with -FromDir the checksums are still verified.

.EXAMPLE
irm https://github.com/RyanTech00/claude-telemetry/releases/latest/download/install.ps1 | iex

.EXAMPLE
& ([scriptblock]::Create((irm https://github.com/RyanTech00/claude-telemetry/releases/latest/download/install.ps1))) -Version 0.5.0

.EXAMPLE
.\install.ps1 -FromDir .\release-assets -InstallDir $env:TEMP\cc-test\bin -NoModifyPath -WhatIf
#>
[CmdletBinding(SupportsShouldProcess = $true)]
param(
    [string]$Version = $env:CC_TELEMETRY_VERSION,
    [string]$InstallDir = $env:CC_TELEMETRY_INSTALL_DIR,
    [string]$FromDir,
    [switch]$NoModifyPath,
    [switch]$DryRun
)

$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'  # Invoke-WebRequest is very slow with the progress bar on 5.1

$Repo = 'RyanTech00/claude-telemetry'
$script:DryRunMode = [bool]($DryRun -or $WhatIfPreference)

function Write-Step([string]$Message) { Write-Host "  $Message" }

function Test-Do([string]$Action) {
    # Every change goes through here, so -DryRun / -WhatIf changes nothing.
    if ($script:DryRunMode) {
        Write-Host "  [dry run] would $Action"
        return $false
    }
    return $true
}

function Get-Target {
    # The machine's own architecture, also when this PowerShell runs emulated
    # (x64 PowerShell on an ARM64 PC reports AMD64 in its environment).
    $arch = $null
    try {
        $arch = (Get-ItemProperty 'HKLM:\SYSTEM\CurrentControlSet\Control\Session Manager\Environment' -Name PROCESSOR_ARCHITECTURE).PROCESSOR_ARCHITECTURE
    } catch { }
    if (-not $arch) { $arch = $env:PROCESSOR_ARCHITEW6432 }
    if (-not $arch) { $arch = $env:PROCESSOR_ARCHITECTURE }
    switch ($arch.ToUpperInvariant()) {
        'AMD64' { return 'x86_64-pc-windows-msvc' }
        'ARM64' { return 'aarch64-pc-windows-msvc' }
        default { throw "Unsupported processor architecture '$arch' (x64 and ARM64 are supported)." }
    }
}

function Read-Sums([string]$Path) {
    $map = @{}
    foreach ($line in Get-Content -LiteralPath $Path) {
        if ($line -match '^([0-9a-fA-F]{64})\s+\*?(\S.*?)\s*$') {
            $map[$Matches[2]] = $Matches[1].ToLowerInvariant()
        }
    }
    return $map
}

function Get-Sha256([string]$Path) {
    # Not Get-FileHash: it honours -WhatIf and returns nothing in a dry run.
    $sha = [Security.Cryptography.SHA256]::Create()
    $stream = [IO.File]::OpenRead($Path)
    try {
        return ([BitConverter]::ToString($sha.ComputeHash($stream)) -replace '-', '').ToLowerInvariant()
    } finally {
        $stream.Dispose()
        $sha.Dispose()
    }
}

function Get-ReleaseFile([string]$BaseUrl, [string]$Name, [string]$Dir) {
    $dest = Join-Path $Dir $Name
    if ($FromDir) {
        $src = Join-Path $FromDir $Name
        if (-not (Test-Path -LiteralPath $src)) { throw "$Name not found in $FromDir" }
        if ($script:DryRunMode) { return $src }
        Copy-Item -LiteralPath $src -Destination $dest -Force
        return $dest
    }
    $url = "$BaseUrl/$Name"
    if (-not (Test-Do "download $url")) { return $null }
    try {
        Invoke-WebRequest -Uri $url -OutFile $dest -UseBasicParsing
    } catch {
        throw "Download failed: $url ($($_.Exception.Message))"
    }
    return $dest
}

function Add-UserPath([string]$Dir, [string]$Entry) {
    # Read and write the raw registry value: [Environment]::SetEnvironmentVariable
    # would turn a REG_EXPAND_SZ Path into REG_SZ and freeze every %VAR% in it.
    $writable = -not $script:DryRunMode
    $key = [Microsoft.Win32.Registry]::CurrentUser.OpenSubKey('Environment', $writable)
    if ($null -eq $key) {
        if (-not (Test-Do "create HKCU\Environment and add $Entry to the user PATH")) { return }
        $key = [Microsoft.Win32.Registry]::CurrentUser.CreateSubKey('Environment')
    }
    try {
        $raw = [string]$key.GetValue('Path', '', [Microsoft.Win32.RegistryValueOptions]::DoNotExpandEnvironmentNames)
        $parts = @($raw -split ';' | Where-Object { $_ })
        $norm = $Dir.TrimEnd('\')
        foreach ($p in $parts) {
            if ([Environment]::ExpandEnvironmentVariables($p).TrimEnd('\') -ieq $norm) {
                Write-Step "$Dir is already on the user PATH"
                return
            }
        }
        if (-not (Test-Do "add $Entry to the front of the user PATH")) { return }
        $key.SetValue('Path', ((@($Entry) + $parts) -join ';'), [Microsoft.Win32.RegistryValueKind]::ExpandString)
    } finally {
        $key.Close()
    }
    # Setting any user variable broadcasts WM_SETTINGCHANGE, so new terminals
    # and Explorer see the new PATH without a sign-out.
    [Environment]::SetEnvironmentVariable('CC_TELEMETRY_PATH_REFRESH', '1', 'User')
    [Environment]::SetEnvironmentVariable('CC_TELEMETRY_PATH_REFRESH', $null, 'User')
    if (-not (($env:Path -split ';') -contains $Dir)) { $env:Path = "$Dir;$env:Path" }
    Write-Step "Added $Entry to the user PATH (open a new terminal to use it)"
}

function Install-CcTelemetry {
    if ([Net.ServicePointManager]::SecurityProtocol -ne 0) {
        # Windows PowerShell 5.1 may default to TLS 1.0; GitHub needs 1.2+.
        [Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12
    }
    $userHome = $env:USERPROFILE
    if (-not $userHome) { $userHome = $HOME }
    $defaultDir = Join-Path $userHome '.claude-telemetry\bin'
    $dir = $InstallDir
    if (-not $dir) { $dir = $defaultDir }
    $dir = [IO.Path]::GetFullPath($dir)

    if ($Version) {
        $v = $Version.Trim().TrimStart('v')
        if ($v -notmatch '^\d+\.\d+\.\d+([-+.][0-9A-Za-z.-]+)?$') { throw "Not a version: '$Version'" }
        $base = "https://github.com/$Repo/releases/download/v$v"
    } else {
        $v = 'latest'
        $base = "https://github.com/$Repo/releases/latest/download"
    }
    $target = Get-Target
    # asset name -> installed name
    $files = [ordered]@{
        "cc-telemetry-$target.exe"  = 'cc-telemetry.exe'
        "cc-telemetryw-$target.exe" = 'cc-telemetryw.exe'
    }

    Write-Host "cc-telemetry installer"
    Write-Step "release:  $v"
    Write-Step "target:   $target"
    Write-Step "folder:   $dir"
    if ($FromDir) { Write-Step "source:   $FromDir" } else { Write-Step "source:   $base" }

    $tmp = Join-Path ([IO.Path]::GetTempPath()) ("cc-telemetry-install-" + [guid]::NewGuid().ToString('N'))
    if (-not $script:DryRunMode) { New-Item -ItemType Directory -Path $tmp -Force | Out-Null }
    try {
        $sumsFile = Get-ReleaseFile $base 'SHA256SUMS' $tmp
        $sums = $null
        if ($sumsFile) { $sums = Read-Sums $sumsFile }
        $downloaded = [ordered]@{}
        foreach ($asset in $files.Keys) {
            $path = Get-ReleaseFile $base $asset $tmp
            if (-not $path) { continue }
            if (-not $sums.ContainsKey($asset)) { throw "$asset is not listed in SHA256SUMS" }
            $actual = Get-Sha256 $path
            if ($actual -ne $sums[$asset]) { throw "Checksum mismatch for $asset (expected $($sums[$asset]), got $actual)" }
            Write-Step "checksum ok: $asset"
            $downloaded[$asset] = $path
        }

        if (Test-Do "create $dir") { New-Item -ItemType Directory -Path $dir -Force | Out-Null }
        foreach ($asset in $files.Keys) {
            $dest = Join-Path $dir $files[$asset]
            if (-not (Test-Do "install $asset as $dest")) { continue }
            # A running exe (the daemon) cannot be overwritten, but it can be
            # renamed: move it aside, put the new one in, clean up if possible.
            $old = "$dest.old"
            if (Test-Path -LiteralPath $old) { Remove-Item -LiteralPath $old -Force -ErrorAction SilentlyContinue }
            if (Test-Path -LiteralPath $dest) { Move-Item -LiteralPath $dest -Destination $old -Force }
            Copy-Item -LiteralPath $downloaded[$asset] -Destination $dest -Force
            try { Unblock-File -LiteralPath $dest } catch { }
            if (Test-Path -LiteralPath $old) { Remove-Item -LiteralPath $old -Force -ErrorAction SilentlyContinue }
        }
    } finally {
        if (Test-Path -LiteralPath $tmp) { Remove-Item -LiteralPath $tmp -Recurse -Force -ErrorAction SilentlyContinue }
    }

    $exe = Join-Path $dir 'cc-telemetry.exe'
    if (-not $script:DryRunMode) {
        $installed = & $exe --version
        Write-Step "installed: $installed"
    }

    if ($NoModifyPath) {
        Write-Step "PATH not changed (-NoModifyPath)"
    } else {
        $entry = $dir
        if ($dir.TrimEnd('\') -ieq $defaultDir.TrimEnd('\') -and $env:USERPROFILE) { $entry = '%USERPROFILE%\.claude-telemetry\bin' }
        Add-UserPath $dir $entry
    }

    # The command to type next: plain 'cc-telemetry' only if that finds this copy.
    $cmd = 'cc-telemetry'
    if (-not $script:DryRunMode) {
        $first = Get-Command cc-telemetry -CommandType Application -ErrorAction SilentlyContinue | Select-Object -First 1
        if (-not $first -or ([IO.Path]::GetFullPath($first.Source) -ine $exe)) {
            $cmd = "& '$exe'"
            if ($first) {
                Write-Warning "Another cc-telemetry comes first on PATH: $($first.Source) (the old Python agent?). Use the full path below; after 'migrate' the old package can be removed with: python -m pip uninstall cc-telemetry"
            }
        }
    }

    if ($env:CC_TELEMETRY_SETUP) {
        # The code holds this machine's key: only setup gets it, and it doesn't stay in this window.
        if (-not (Test-Do "set this computer up with the code from the dashboard")) { return }
        Write-Host ""
        try {
            & $exe setup
            if ($LASTEXITCODE -ne 0) { throw "the program is installed, but setup didn't finish (see above)" }
        } finally {
            Remove-Item Env:CC_TELEMETRY_SETUP -ErrorAction SilentlyContinue
        }
        return
    }

    $config = Join-Path $userHome '.claude-telemetry\config.json'
    Write-Host ""
    if (Test-Path -LiteralPath $config) {
        Write-Host "Existing setup found. Next step, move it to the native agent:"
        Write-Host "    $cmd migrate"
    } else {
        Write-Host "Next step:"
        Write-Host "    $cmd setup"
    }
}

try {
    Install-CcTelemetry
} catch {
    Write-Host "cc-telemetry install failed: $($_.Exception.Message)" -ForegroundColor Red
    # exit only when run as a file; under 'irm | iex' that would close the window.
    if ($PSCommandPath) { exit 1 }
}

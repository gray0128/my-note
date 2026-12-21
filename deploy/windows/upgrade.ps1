#Requires -Version 5.1
<#
.SYNOPSIS
  Explicit out-of-process SHA-256 verified Windows upgrader / installer for `mynote.exe` (D13 / ADR-09).

.DESCRIPTION
  Downloads `mynote-x86_64-pc-windows-msvc.zip` and `SHA256SUMS.txt`, strictly verifies
  `Get-FileHash -Algorithm SHA256` against `SHA256SUMS.txt` BEFORE stopping the running daemon,
  invokes `uninstall-daemon-task.ps1 -StopOnly` to release the `.exe` handle lock, backs up the
  previous `mynote.exe` to `<DataDir>\backups\mynote.prev.exe` when `<DataDir>\mynote.db` exists,
  replaces `mynote.exe`, refreshes already-installed official plugins in `<DataDir>\plugins\<id>`
  without touching `plugin_options.json` or force-enabling unchosen plugins, updates local helper
  scripts under `<TaskDir>`, and runs `install-daemon-task.ps1` (which restarts the daemon only
  when `mynote.db` already exists and `-NoRestart` is not set).
#>
[CmdletBinding()]
param(
    [Parameter()]
    [string]$Version = '',

    [Parameter()]
    [string]$BaseUrl = 'https://github.com/gray0128/my-note/releases',

    [Parameter()]
    [string]$InstallDir = '',

    [Parameter()]
    [string]$DataDir = '',

    [Parameter()]
    [string]$TaskDir = '',

    [Parameter()]
    [ValidateNotNullOrEmpty()]
    [string]$TaskName = 'MyNoteDaemon',

    [Parameter()]
    [switch]$NoRestart,

    [Parameter()]
    [switch]$DryRun
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

if ($TaskName -notmatch '^[A-Za-z0-9._-]+$') {
    throw "Invalid -TaskName '$TaskName'. Only ASCII letters, digits, '.', '_', and '-' are allowed."
}

try {
    [Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12
} catch {
}

function Normalize-WindowsDir {
    param([Parameter(Mandatory = $true)][string]$RawPath)

    $full = [System.IO.Path]::GetFullPath($RawPath)
    $root = [System.IO.Path]::GetPathRoot($full)
    if (-not [string]::IsNullOrEmpty($root) -and $full.Length -gt $root.Length) {
        $full = $full.TrimEnd('\', '/')
    }
    return $full
}

function Set-OwnerOnlyAcl {
    param(
        [Parameter(Mandatory = $true)][string]$TargetPath,
        [Parameter(Mandatory = $true)][Security.Principal.SecurityIdentifier]$UserSid,
        [switch]$IsDirectory
    )

    $systemSid = New-Object Security.Principal.SecurityIdentifier('S-1-5-18')
    $adminsSid = New-Object Security.Principal.SecurityIdentifier('S-1-5-32-544')

    if ($IsDirectory) {
        $acl = New-Object System.Security.AccessControl.DirectorySecurity
        $acl.SetAccessRuleProtection($true, $false)
        $inh = [System.Security.AccessControl.InheritanceFlags]'ContainerInherit, ObjectInherit'
        $prop = [System.Security.AccessControl.PropagationFlags]::None
        foreach ($sid in @($UserSid, $systemSid, $adminsSid)) {
            $rule = New-Object System.Security.AccessControl.FileSystemAccessRule($sid, 'FullControl', $inh, $prop, 'Allow')
            $acl.AddAccessRule($rule)
        }
        [System.IO.Directory]::SetAccessControl($TargetPath, $acl)
    } else {
        $acl = New-Object System.Security.AccessControl.FileSecurity
        $acl.SetAccessRuleProtection($true, $false)
        foreach ($sid in @($UserSid, $systemSid, $adminsSid)) {
            $rule = New-Object System.Security.AccessControl.FileSystemAccessRule($sid, 'FullControl', 'Allow')
            $acl.AddAccessRule($rule)
        }
        [System.IO.File]::SetAccessControl($TargetPath, $acl)
    }
}

function Test-ValidSemverTag {
    param([string]$Candidate)
    return ($Candidate -match '^v(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)(-[0-9A-Za-z.-]+)?$')
}

function Resolve-LatestReleaseTag {
    param([Parameter(Mandatory = $true)][string]$NormalizedBaseUrl)

    $defaultBase = 'https://github.com/gray0128/my-note/releases'
    if ([string]::Equals($NormalizedBaseUrl, $defaultBase, [System.StringComparison]::OrdinalIgnoreCase)) {
        try {
            $apiResp = Invoke-RestMethod -Uri 'https://api.github.com/repos/gray0128/my-note/releases/latest' `
                -Headers @{ 'User-Agent' = 'mynote-windows-upgrader' } `
                -TimeoutSec 20 `
                -ErrorAction Stop
            if ($null -ne $apiResp -and -not [string]::IsNullOrWhiteSpace([string]$apiResp.tag_name)) {
                $cand = ([string]$apiResp.tag_name).Trim()
                if (Test-ValidSemverTag -Candidate $cand) {
                    return $cand
                }
            }
        } catch {
        }
    }

    try {
        $req = [System.Net.HttpWebRequest]::Create("$NormalizedBaseUrl/latest")
        $req.Method = 'HEAD'
        $req.AllowAutoRedirect = $true
        $req.UserAgent = 'mynote-windows-upgrader'
        $req.Timeout = 20000
        $resp = $req.GetResponse()
        try {
            $finalUri = $resp.ResponseUri.AbsoluteUri
            if ($finalUri -match '/tag/(v[^/?#]+)') {
                $cand = $Matches[1]
                if (Test-ValidSemverTag -Candidate $cand) {
                    return $cand
                }
            }
        } finally {
            $resp.Close()
        }
    } catch {
    }

    throw "Failed to resolve latest release tag from '$NormalizedBaseUrl'; pass -Version vX.Y.Z explicitly."
}

function Get-ExpectedSha256FromSums {
    param(
        [Parameter(Mandatory = $true)][string]$SumsPath,
        [Parameter(Mandatory = $true)][string]$AssetName
    )

    $matchesFound = New-Object System.Collections.Generic.List[string]
    foreach ($rawLine in (Get-Content -LiteralPath $SumsPath -Encoding UTF8)) {
        $line = $rawLine.Trim()
        if ([string]::IsNullOrWhiteSpace($line)) {
            continue
        }
        if ($line -match '^([0-9A-Fa-f]{64})\s+\*?(\./)?(.+)$') {
            $hashHex = $Matches[1].ToLowerInvariant()
            $fileRef = $Matches[3].Trim()
            if ([string]::Equals($fileRef, $AssetName, [System.StringComparison]::Ordinal)) {
                $matchesFound.Add($hashHex)
            }
        }
    }

    if ($matchesFound.Count -ne 1) {
        throw "Expected exactly 1 SHA-256 entry for '$AssetName' in SHA256SUMS.txt, found $($matchesFound.Count)."
    }
    return $matchesFound[0]
}

$trimmedBaseUrl = $BaseUrl.Trim().TrimEnd('/')
if ($trimmedBaseUrl -notmatch '^(https://|http://127\.0\.0\.1([:/]|$)|http://localhost([:/]|$)|http://\[::1\]([:/]|$))') {
    throw "Refusing insecure or invalid -BaseUrl '$BaseUrl' (https:// or loopback http:// required)."
}

$identity = [Security.Principal.WindowsIdentity]::GetCurrent()
$currentUserSidObj = $identity.User
if ($null -eq $currentUserSidObj) {
    throw "Could not resolve current Windows user SID."
}

$resolvedTaskDir = if (-not [string]::IsNullOrWhiteSpace($TaskDir)) {
    Normalize-WindowsDir -RawPath $TaskDir
} elseif (-not [string]::IsNullOrWhiteSpace($env:LOCALAPPDATA)) {
    Normalize-WindowsDir -RawPath (Join-Path $env:LOCALAPPDATA 'mynote-task')
} elseif (-not [string]::IsNullOrWhiteSpace($env:USERPROFILE)) {
    Normalize-WindowsDir -RawPath (Join-Path $env:USERPROFILE 'AppData\Local\mynote-task')
} else {
    throw "Could not resolve %LOCALAPPDATA% or %USERPROFILE% for -TaskDir."
}

$metaPath = Join-Path $resolvedTaskDir "$TaskName.json"
$prevMeta = $null
if (Test-Path -LiteralPath $metaPath -PathType Leaf) {
    try {
        $prevMeta = Get-Content -LiteralPath $metaPath -Raw -Encoding UTF8 | ConvertFrom-Json
    } catch {
        $prevMeta = $null
    }
}

$resolvedInstallDir = if (-not [string]::IsNullOrWhiteSpace($InstallDir)) {
    Normalize-WindowsDir -RawPath $InstallDir
} elseif ($null -ne $prevMeta -and -not [string]::IsNullOrWhiteSpace([string]$prevMeta.bin_path)) {
    Normalize-WindowsDir -RawPath (Split-Path -Parent ([string]$prevMeta.bin_path))
} elseif (-not [string]::IsNullOrWhiteSpace($env:LOCALAPPDATA)) {
    Normalize-WindowsDir -RawPath (Join-Path $env:LOCALAPPDATA 'Programs\mynote')
} elseif (-not [string]::IsNullOrWhiteSpace($env:USERPROFILE)) {
    Normalize-WindowsDir -RawPath (Join-Path $env:USERPROFILE 'AppData\Local\Programs\mynote')
} else {
    throw "Could not resolve target install directory; pass -InstallDir explicitly."
}

$resolvedDataDir = if (-not [string]::IsNullOrWhiteSpace($DataDir)) {
    Normalize-WindowsDir -RawPath $DataDir
} elseif (-not [string]::IsNullOrWhiteSpace($env:MYNOTE_DATA_DIR)) {
    Normalize-WindowsDir -RawPath $env:MYNOTE_DATA_DIR
} elseif ($null -ne $prevMeta -and -not [string]::IsNullOrWhiteSpace([string]$prevMeta.data_dir)) {
    Normalize-WindowsDir -RawPath ([string]$prevMeta.data_dir)
} elseif (-not [string]::IsNullOrWhiteSpace($env:LOCALAPPDATA)) {
    Normalize-WindowsDir -RawPath (Join-Path $env:LOCALAPPDATA 'mynote')
} elseif (-not [string]::IsNullOrWhiteSpace($env:USERPROFILE)) {
    Normalize-WindowsDir -RawPath (Join-Path $env:USERPROFILE 'AppData\Local\mynote')
} else {
    throw "Could not resolve target data directory; pass -DataDir explicitly."
}

$targetPort = 19876
if ($null -ne $prevMeta -and $null -ne $prevMeta.port) {
    $parsedPort = [int]$prevMeta.port
    if ($parsedPort -ge 1 -and $parsedPort -le 65535) {
        $targetPort = $parsedPort
    }
}

$targetMode = 'Auto'
if ($null -ne $prevMeta -and ([string]$prevMeta.registration_mode) -eq 'RegistryRun') {
    $targetMode = 'RegistryRun'
}

$tag = if (-not [string]::IsNullOrWhiteSpace($Version)) {
    $vTrim = $Version.Trim()
    $normalizedTag = if ($vTrim.StartsWith('v')) { $vTrim } else { "v$vTrim" }
    if (-not (Test-ValidSemverTag -Candidate $normalizedTag)) {
        throw "Invalid -Version '$Version' (expected vX.Y.Z)."
    }
    $normalizedTag
} else {
    Resolve-LatestReleaseTag -NormalizedBaseUrl $trimmedBaseUrl
}

$assetName = 'mynote-x86_64-pc-windows-msvc.zip'
$zipUrl = "$trimmedBaseUrl/download/$tag/$assetName"
$sumsUrl = "$trimmedBaseUrl/download/$tag/SHA256SUMS.txt"
$targetExe = Join-Path $resolvedInstallDir 'mynote.exe'
$dbPath = Join-Path $resolvedDataDir 'mynote.db'
$dbExists = Test-Path -LiteralPath $dbPath -PathType Leaf

if ($DryRun) {
    Write-Host 'my-note upgrade.ps1 dry-run plan:'
    Write-Host "  Mode:           $(if ($dbExists) { 'upgrade' } else { 'fresh-install' })"
    Write-Host "  Version:        $tag"
    Write-Host "  ArchiveUrl:     $zipUrl"
    Write-Host "  Sha256SumsUrl:  $sumsUrl"
    Write-Host "  TargetExe:      $targetExe"
    Write-Host "  DataDir:        $resolvedDataDir (mynote.db exists: $dbExists)"
    Write-Host "  TaskDir:        $resolvedTaskDir"
    Write-Host "  RestartDaemon:  $($dbExists -and (-not $NoRestart))"
    exit 0
}

$tmpRoot = Join-Path ([System.IO.Path]::GetTempPath()) ("mynote-win-upgrade-" + [guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Path $tmpRoot -Force | Out-Null
try {
    Set-OwnerOnlyAcl -TargetPath $tmpRoot -UserSid $currentUserSidObj -IsDirectory

    $sumsFile = Join-Path $tmpRoot 'SHA256SUMS.txt'
    $zipFile = Join-Path $tmpRoot $assetName

    Write-Host "Downloading $assetName and SHA256SUMS.txt ($tag)..."
    Invoke-WebRequest -Uri $sumsUrl -OutFile $sumsFile -UseBasicParsing -TimeoutSec 30
    Invoke-WebRequest -Uri $zipUrl -OutFile $zipFile -UseBasicParsing -TimeoutSec 120

    if (-not (Test-Path -LiteralPath $sumsFile -PathType Leaf) -or (Get-Item -LiteralPath $sumsFile).Length -le 0) {
        throw "Downloaded SHA256SUMS.txt is missing or empty."
    }
    if (-not (Test-Path -LiteralPath $zipFile -PathType Leaf) -or (Get-Item -LiteralPath $zipFile).Length -le 0) {
        throw "Downloaded '$assetName' is missing or empty."
    }

    $expectedHash = Get-ExpectedSha256FromSums -SumsPath $sumsFile -AssetName $assetName
    $actualHash = (Get-FileHash -LiteralPath $zipFile -Algorithm SHA256).Hash.ToLowerInvariant()
    if ($actualHash -ne $expectedHash) {
        throw "SHA-256 verification failed for '$assetName': expected $expectedHash, got $actualHash. Running daemon and installed files were left untouched."
    }
    Write-Host "Verified SHA-256 ($actualHash)."

    $extractDir = Join-Path $tmpRoot 'extract'
    New-Item -ItemType Directory -Path $extractDir -Force | Out-Null
    Expand-Archive -LiteralPath $zipFile -DestinationPath $extractDir -Force

    $stageDir = Join-Path $extractDir 'mynote-x86_64-pc-windows-msvc'
    if (-not (Test-Path -LiteralPath $stageDir -PathType Container) -and (Test-Path -LiteralPath (Join-Path $extractDir 'mynote.exe') -PathType Leaf)) {
        $stageDir = $extractDir
    }

    $stagedExe = Join-Path $stageDir 'mynote.exe'
    $stagedInstallTask = Join-Path $stageDir 'deploy\windows\install-daemon-task.ps1'
    $stagedUninstallTask = Join-Path $stageDir 'deploy\windows\uninstall-daemon-task.ps1'
    $stagedUpgradeScript = Join-Path $stageDir 'deploy\windows\upgrade.ps1'

    foreach ($reqFile in @($stagedExe, $stagedInstallTask, $stagedUninstallTask)) {
        if (-not (Test-Path -LiteralPath $reqFile -PathType Leaf) -or (Get-Item -LiteralPath $reqFile).Length -le 0) {
            throw "Release bundle is missing required file '$reqFile'."
        }
    }

    # --- Verification succeeded; stop running daemon to release .exe handle lock ---
    $stopCandidates = @(
        (Join-Path $resolvedTaskDir 'uninstall-daemon-task.ps1'),
        $(if (-not [string]::IsNullOrWhiteSpace($PSScriptRoot)) { Join-Path $PSScriptRoot 'uninstall-daemon-task.ps1' } else { '' }),
        $stagedUninstallTask
    )
    $stopScript = $null
    foreach ($cand in $stopCandidates) {
        if (-not [string]::IsNullOrWhiteSpace($cand) -and (Test-Path -LiteralPath $cand -PathType Leaf)) {
            $stopScript = $cand
            break
        }
    }
    if ($null -eq $stopScript) {
        throw "Could not locate uninstall-daemon-task.ps1 to stop running daemon."
    }

    & $stopScript -TaskName $TaskName -BinPath $targetExe -DataDir $resolvedDataDir -StopOnly

    if ($dbExists -and (Test-Path -LiteralPath $targetExe -PathType Leaf)) {
        $backupsDir = Join-Path $resolvedDataDir 'backups'
        if (-not (Test-Path -LiteralPath $backupsDir -PathType Container)) {
            New-Item -ItemType Directory -Path $backupsDir -Force | Out-Null
        }
        Set-OwnerOnlyAcl -TargetPath $backupsDir -UserSid $currentUserSidObj -IsDirectory
        $backupExe = Join-Path $backupsDir 'mynote.prev.exe'
        Copy-Item -LiteralPath $targetExe -Destination $backupExe -Force
        Set-OwnerOnlyAcl -TargetPath $backupExe -UserSid $currentUserSidObj
        Write-Host "Backed up previous binary to '$backupExe'."
    }

    if (-not (Test-Path -LiteralPath $resolvedInstallDir -PathType Container)) {
        New-Item -ItemType Directory -Path $resolvedInstallDir -Force | Out-Null
    }
    $tmpTargetExe = Join-Path $resolvedInstallDir ("mynote.new." + $PID + ".exe")
    Copy-Item -LiteralPath $stagedExe -Destination $tmpTargetExe -Force
    Move-Item -LiteralPath $tmpTargetExe -Destination $targetExe -Force
    Write-Host "Installed '$targetExe'."

    $desktopWasRunning = $false
    $targetDesktopExe = Join-Path $resolvedInstallDir 'mynote-desktop.exe'
    $stagedDesktopExe = Join-Path $stageDir 'mynote-desktop.exe'
    if ((Test-Path -LiteralPath $stagedDesktopExe -PathType Leaf) -and ((Get-Item -LiteralPath $stagedDesktopExe).Length -gt 0)) {
        if (-not $NoRestart) {
            $runningDesktop = @(Get-Process -Name 'mynote-desktop' -ErrorAction SilentlyContinue)
            if ($runningDesktop.Count -gt 0) {
                $desktopWasRunning = $true
                foreach ($dp in $runningDesktop) {
                    try { $dp | Stop-Process -ErrorAction SilentlyContinue } catch {}
                }
                Start-Sleep -Milliseconds 400
            }
        }
        if ($dbExists -and (Test-Path -LiteralPath $targetDesktopExe -PathType Leaf)) {
            $backupsDir = Join-Path $resolvedDataDir 'backups'
            if (-not (Test-Path -LiteralPath $backupsDir -PathType Container)) {
                New-Item -ItemType Directory -Path $backupsDir -Force | Out-Null
            }
            Set-OwnerOnlyAcl -TargetPath $backupsDir -UserSid $currentUserSidObj -IsDirectory
            $backupDesktopExe = Join-Path $backupsDir 'mynote-desktop.prev.exe'
            Copy-Item -LiteralPath $targetDesktopExe -Destination $backupDesktopExe -Force
            Set-OwnerOnlyAcl -TargetPath $backupDesktopExe -UserSid $currentUserSidObj
        }
        $tmpDesktopExe = Join-Path $resolvedInstallDir ("mynote-desktop.new." + $PID + ".exe")
        Copy-Item -LiteralPath $stagedDesktopExe -Destination $tmpDesktopExe -Force
        Move-Item -LiteralPath $tmpDesktopExe -Destination $targetDesktopExe -Force
        Write-Host "Installed '$targetDesktopExe'."
    }

    # Refresh ONLY already-installed official plugins; preserve plugin_options.json and never force-install unchosen plugins.
    $pluginsRoot = Join-Path $resolvedDataDir 'plugins'
    $stagedPluginsRoot = Join-Path $stageDir 'plugins'
    if ((Test-Path -LiteralPath $pluginsRoot -PathType Container) -and (Test-Path -LiteralPath $stagedPluginsRoot -PathType Container)) {
        foreach ($srcPlugin in @(Get-ChildItem -LiteralPath $stagedPluginsRoot -Directory)) {
            $manifestFile = Join-Path $srcPlugin.FullName 'plugin.toml'
            if (-not (Test-Path -LiteralPath $manifestFile -PathType Leaf)) {
                continue
            }
            $dstPlugin = Join-Path $pluginsRoot $srcPlugin.Name
            if (-not (Test-Path -LiteralPath $dstPlugin -PathType Container)) {
                continue
            }
            Copy-Item -LiteralPath $manifestFile -Destination (Join-Path $dstPlugin 'plugin.toml') -Force
            foreach ($rtFile in @(Get-ChildItem -LiteralPath $srcPlugin.FullName -File | Where-Object { $_.Extension -in @('.wasm', '.py') })) {
                Copy-Item -LiteralPath $rtFile.FullName -Destination (Join-Path $dstPlugin $rtFile.Name) -Force
            }
            Write-Host "Refreshed installed official plugin '$($srcPlugin.Name)'."
        }
    }

    if (-not (Test-Path -LiteralPath $resolvedTaskDir -PathType Container)) {
        New-Item -ItemType Directory -Path $resolvedTaskDir -Force | Out-Null
    }
    Set-OwnerOnlyAcl -TargetPath $resolvedTaskDir -UserSid $currentUserSidObj -IsDirectory

    foreach ($helperSrc in @($stagedInstallTask, $stagedUninstallTask, $stagedUpgradeScript)) {
        if (Test-Path -LiteralPath $helperSrc -PathType Leaf) {
            $helperDst = Join-Path $resolvedTaskDir ([System.IO.Path]::GetFileName($helperSrc))
            [System.IO.File]::Copy($helperSrc, $helperDst, $true)
            Set-OwnerOnlyAcl -TargetPath $helperDst -UserSid $currentUserSidObj
        }
    }

    $installParams = @{
        BinPath  = $targetExe
        DataDir  = $resolvedDataDir
        Port     = $targetPort
        TaskName = $TaskName
        Mode     = $targetMode
    }
    if ($NoRestart) {
        $installParams['NoStart'] = $true
    }
    & $stagedInstallTask @installParams

    if (-not $dbExists -and (Test-Path -LiteralPath $dbPath)) {
        throw "Anti-wipe invariant violated: '$dbPath' was unexpectedly created during fresh install."
    }

    $verOut = & $targetExe --version
    if ($LASTEXITCODE -ne 0) {
        throw "Upgraded binary '$targetExe --version' failed with exit code $LASTEXITCODE."
    }
    Write-Host "Verified binary: $verOut"

    if ($dbExists -and (-not $NoRestart) -and ($desktopWasRunning -or ($env:MYNOTE_RELAUNCH_DESKTOP -eq '1')) -and (Test-Path -LiteralPath $targetDesktopExe -PathType Leaf)) {
        Start-Process -FilePath $targetDesktopExe -ArgumentList '--activate' | Out-Null
        Write-Host "Restarted '$targetDesktopExe'."
    }
} finally {
    Remove-Item -LiteralPath $tmpRoot -Recurse -Force -ErrorAction SilentlyContinue
}

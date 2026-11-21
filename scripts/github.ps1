# GitHub helpers for publishing releases from a local build. Dot-source this file.
# The token comes from $env:GITHUB_TOKEN or Git Credential Manager (whatever `git push` uses), is
# kept in memory only, and is never written to disk or passed on a command line.

[Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12

function Get-GitHubToken {
    if ($env:GITHUB_TOKEN) { return $env:GITHUB_TOKEN }
    # Feed the request from a file: Windows PowerShell's pipes and redirected stdin prepend a BOM,
    # which git rejects. The request holds no secret.
    $req = Join-Path ([IO.Path]::GetTempPath()) 'dxf-viewer-credential-request.txt'
    [IO.File]::WriteAllText($req, "protocol=https`nhost=github.com`n`n", [Text.Encoding]::ASCII)
    try { $out = (& cmd.exe /d /c "git -c credential.interactive=never credential fill < `"$req`"" 2>$null) -join "`n" }
    finally { Remove-Item -LiteralPath $req -ErrorAction SilentlyContinue }
    $line = ($out -split "`n") | Where-Object { $_ -like 'password=*' } | Select-Object -First 1
    if (-not $line) { throw 'No GitHub credential found. Run `git push` once (to sign in) or set GITHUB_TOKEN.' }
    return $line.Substring(9).Trim()
}

function Invoke-GitHub {
    param([string]$Method = 'GET', [string]$Uri, $Body, [string]$InFile, [string]$ContentType = 'application/json')
    if (-not $script:GitHubToken) { $script:GitHubToken = Get-GitHubToken }
    $h = @{
        Authorization          = "Bearer $script:GitHubToken"
        Accept                 = 'application/vnd.github+json'
        'User-Agent'           = 'dxf-viewer-release'
        'X-GitHub-Api-Version' = '2022-11-28'
    }
    if (-not $Uri.StartsWith('http')) { $Uri = "https://api.github.com$Uri" }
    $args2 = @{ Method = $Method; Uri = $Uri; Headers = $h; UseBasicParsing = $true }
    if ($InFile) { $args2.InFile = $InFile; $args2.ContentType = $ContentType }
    elseif ($null -ne $Body) {
        $args2.Body = [Text.Encoding]::UTF8.GetBytes(($Body | ConvertTo-Json -Depth 6))
        $args2.ContentType = 'application/json; charset=utf-8'
    }
    Invoke-RestMethod @args2
}

# Create release v<Version> on <Repo> with the given files attached. Skips if the tag already exists.
function Publish-GitHubRelease {
    param([string]$Repo, [string]$Version, [string[]]$Files, [string]$Notes)
    $tag = "v$Version"
    try {
        $existing = Invoke-GitHub -Uri "/repos/$Repo/releases/tags/$tag"
        Write-Host "GitHub release $tag already exists: $($existing.html_url)"
        return
    } catch {
        if ($_.Exception.Response.StatusCode.value__ -ne 404) { throw }
    }
    $rel = Invoke-GitHub -Method POST -Uri "/repos/$Repo/releases" -Body @{
        tag_name = $tag; name = "DXF Viewer $Version"; body = $Notes; draft = $false; prerelease = $false
    }
    foreach ($f in $Files) {
        $name = [IO.Path]::GetFileName($f)
        $up = ($rel.upload_url -replace '\{.*$', '') + '?name=' + [Uri]::EscapeDataString($name)
        Invoke-GitHub -Method POST -Uri $up -InFile $f -ContentType 'application/octet-stream' | Out-Null
        Write-Host "  uploaded $name"
    }
    Write-Host "GitHub release: $($rel.html_url)"
}

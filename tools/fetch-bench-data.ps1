param([switch]$Force)

$ErrorActionPreference = 'Stop'
[Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12

$root = Join-Path (Split-Path $PSScriptRoot -Parent) '.pi\artifacts\bench\corpora'
$cacheDir = Join-Path $env:LOCALAPPDATA 'WettekNotes\cache'
$checksumPath = Join-Path $cacheDir 'bench-checksums.json'
New-Item -ItemType Directory -Force -Path $root, $cacheDir | Out-Null

function Get-Sha256([string]$Path) {
    $sha = [System.Security.Cryptography.SHA256]::Create()
    $fs = [System.IO.File]::OpenRead($Path)
    try {
        return ([BitConverter]::ToString($sha.ComputeHash($fs)) -replace '-', '').ToLowerInvariant()
    } finally {
        $fs.Dispose()
        $sha.Dispose()
    }
}

function Write-Utf8NoBom([string]$Path, [string]$Content) {
    $enc = New-Object System.Text.UTF8Encoding($false)
    [System.IO.File]::WriteAllText($Path, $Content, $enc)
}

function Save-Checksum([string]$Path) {
    $hash = Get-Sha256 $Path
    $data = @{}
    if (Test-Path $checksumPath) {
        $raw = Get-Content $checksumPath -Raw -Encoding UTF8
        if ($raw.Trim()) {
            $obj = $raw | ConvertFrom-Json
            foreach ($p in $obj.PSObject.Properties) { $data[$p.Name] = $p.Value }
        }
    }
    $data[$Path] = $hash
    Write-Utf8NoBom $checksumPath ($data | ConvertTo-Json -Depth 4)
}

function Save-GroundTruth($Turns, [string]$Lang, [string]$AudioPath, [string]$OutDir, [string]$Source) {
    $speakers = @($Turns | ForEach-Object { $_.speaker } | Sort-Object -Unique)
    $fullText = ($Turns | ForEach-Object { $_.text }) -join ' '
    $gt = [ordered]@{
        lang = $Lang
        source = $Source
        audio = $AudioPath
        speakers = $speakers
        turns = $Turns
        text = $fullText
    }
    $gtPath = Join-Path $OutDir 'ground_truth.json'
    Write-Utf8NoBom $gtPath ($gt | ConvertTo-Json -Depth 8)
    Save-Checksum $gtPath
    Write-Host "wrote $gtPath ($($Turns.Count) turns, $($speakers.Count) speakers)"
}

function Get-WavDuration([string]$WavPath) {
    $out = & ffprobe -v error -show_entries format=duration -of csv=p=0 $WavPath 2>&1
    return [double]($out | Select-Object -First 1)
}

function Fetch-Ted([string]$Slug, [string]$Lang, [double]$MaxSec = 180) {
    $outDir = Join-Path $root "ted-$Lang"
    New-Item -ItemType Directory -Force -Path $outDir | Out-Null
    $wavPath = Join-Path $outDir 'audio.wav'
    $gtPath = Join-Path $outDir 'ground_truth.json'
    $gtOk = (Test-Path $gtPath) -and (((Get-Content $gtPath -Raw | ConvertFrom-Json).turns | Measure-Object).Count -gt 0)
    if ((Test-Path $wavPath) -and $gtOk -and -not $Force) {
        Write-Host "skip ted-$Lang (already present)"
        return
    }
    $url = "https://www.ted.com/talks/$Slug`?language=$Lang"
    $htmlPath = Join-Path $outDir 'page.html'
    & curl.exe -sSL --fail --max-time 60 -o $htmlPath $url
    if ($LASTEXITCODE -ne 0) { throw "TED page download failed ($LASTEXITCODE)" }
    $html = [System.Text.Encoding]::UTF8.GetString([System.IO.File]::ReadAllBytes($htmlPath))
    $m = [regex]::Match($html, '<script id="__NEXT_DATA__" type="application/json">(.*?)</script>')
    if (-not $m.Success) { throw "TED __NEXT_DATA__ not found for $Slug" }
    $data = $m.Groups[1].Value | ConvertFrom-Json
    $paras = $data.props.pageProps.transcriptData.translation.paragraphs

    $rawTurns = @()
    $charCounts = @{}
    $lastSpeaker = $null
    $re = [regex]'^\s*([A-Za-z0-9. ]{1,30}?)\s*:\s*(.*)$'
    foreach ($p in $paras) {
        foreach ($c in $p.cues) {
            $t = [double]$c.time / 1000.0
            if ($t -gt $MaxSec) { break }
            foreach ($line in ($c.text -split "`n")) {
                $txt = $line.Trim()
                if (-not $txt) { continue }
                if ($txt -match '^\[[^\]]+\]$') { continue }
                $txt = [regex]::Replace($txt, '\[[^\]]*\]', '').Trim()
                if (-not $txt) { continue }
                $spk = $lastSpeaker
                $body = $txt
                $mm = $re.Match($txt)
                if ($mm.Success -and $mm.Groups[1].Value.Trim().Length -le 20) {
                    $spk = $mm.Groups[1].Value.Trim()
                    $body = $mm.Groups[2].Value.Trim()
                }
                if (-not $spk) { $spk = "SPEAKER_A" }
                $lastSpeaker = $spk
                $charCounts[$spk] = ($charCounts[$spk] -as [int]) + $body.Length
                if ($rawTurns.Count -gt 0 -and $rawTurns[-1].raw -eq $spk) {
                    $rawTurns[-1].text = ($rawTurns[-1].text + ' ' + $body).Trim()
                } else {
                    $rawTurns += [ordered]@{ start = $t; raw = $spk; text = $body }
                }
            }
        }
    }
    $top2 = @($charCounts.GetEnumerator() | Sort-Object -Property Value -Descending | Select-Object -First 2 | ForEach-Object { $_.Key })
    $map = @{}
    foreach ($spk in $top2) { $map[$spk] = "SPEAKER_" + [char](65 + $map.Count) }
    $turns = @()
    foreach ($rt in $rawTurns) {
        if (-not $map.ContainsKey($rt.raw)) { continue }
        $id = $map[$rt.raw]
        if ($turns.Count -gt 0 -and $turns[-1].speaker -eq $id) {
            $turns[-1].text = ($turns[-1].text + ' ' + $rt.text).Trim()
        } else {
            $turns += [ordered]@{ start = $rt.start; end = $rt.start; speaker = $id; text = $rt.text }
        }
    }
    if ($turns.Count -lt 2) { throw "TED transcript had <2 turns for $Slug" }

    if (-not (Test-Path $wavPath) -or $Force) {
        & yt-dlp --no-playlist -q -f "bestaudio/best" -o (Join-Path $outDir 'source.%(ext)s') "https://www.ted.com/talks/$Slug"
        $src = Get-ChildItem $outDir -Filter 'source.*' | Select-Object -First 1
        $dur = [Math]::Min($MaxSec, [double]$turns[-1].start + 8.0)
        & ffmpeg -y -v error -i $src.FullName -t $dur -ac 1 -ar 16000 $wavPath
    }
    $audioDur = Get-WavDuration $wavPath
    $filtered = @()
    for ($i = 0; $i -lt $turns.Count; $i++) {
        $end = if ($i + 1 -lt $turns.Count) { [double]$turns[$i + 1].start } else { $audioDur }
        $start = [double]$turns[$i].start
        $end = [Math]::Min($end, $audioDur)
        if ($start -lt $audioDur -and $end -gt $start) {
            $filtered += [ordered]@{ start = [Math]::Round($start, 3); end = [Math]::Round($end, 3); speaker = $turns[$i].speaker; text = $turns[$i].text }
        }
    }
    Save-GroundTruth $filtered $Lang $wavPath $outDir $url
}

function Fetch-Ami([double]$StartSec = 120, [double]$DurSec = 180) {
    $outDir = Join-Path $root 'ami-ES2004a-en'
    New-Item -ItemType Directory -Force -Path $outDir | Out-Null
    $wavPath = Join-Path $outDir 'audio.wav'
    $gtPath = Join-Path $outDir 'ground_truth.json'
    $gtOk = (Test-Path $gtPath) -and (((Get-Content $gtPath -Raw | ConvertFrom-Json).turns | Measure-Object).Count -gt 0)
    if ((Test-Path $wavPath) -and $gtOk -and -not $Force) {
        Write-Host "skip ami-ES2004a-en (already present)"
        return
    }
    $base = 'https://groups.inf.ed.ac.uk/ami/AMICorpusMirror/amicorpus/ES2004a'
    $mixPath = Join-Path $outDir 'ES2004a.Mix-Headset.wav'
    $htmlPath = Join-Path $outDir 'ES2004a.Transcript.html'
    if (-not (Test-Path $mixPath) -or $Force) {
        & curl.exe -sSL --fail --max-time 180 -o $mixPath "$base/audio/ES2004a.Mix-Headset.wav"
        if ($LASTEXITCODE -ne 0) {
            Write-Warning "AMI mirror unavailable ($LASTEXITCODE) - skipping AMI ES2004a"
            return
        }
    }
    Save-Checksum $mixPath
    if (-not (Test-Path $htmlPath) -or $Force) {
        & curl.exe -sSL --fail --max-time 60 -o $htmlPath "$base/browsable/ES2004a.Transcript.html"
        if ($LASTEXITCODE -ne 0) { throw "AMI transcript download failed ($LASTEXITCODE)" }
        Save-Checksum $htmlPath
    }
    $html = Get-Content $htmlPath -Raw -Encoding Default
    $pattern = [regex]'(?s)bgcolor="(#?[0-9a-fA-F]+)"\s+onclick="playFrom2\(''([0-9.]+)'',\s*true\)">.*?<b><a [^>]*>(.*?)</a></b>.*?\[(\d+):(\d+)\]'
    $matches = $pattern.Matches($html)
    $colors = @{}
    $allTurns = @()
    foreach ($m in $matches) {
        $col = $m.Groups[1].Value.ToLowerInvariant()
        if (-not $colors.ContainsKey($col)) { $colors[$col] = "SPEAKER_" + $colors.Count }
        $start = [double]$m.Groups[2].Value
        $end = [double]$m.Groups[4].Value * 60 + [double]$m.Groups[5].Value
        $txt = [System.Net.WebUtility]::HtmlDecode(($m.Groups[3].Value -replace '\s+', ' ').Trim())
        if ($txt -and $end -gt $start) {
            $allTurns += [ordered]@{ start = $start; end = $end; speaker = $colors[$col]; text = $txt }
        }
    }
    if (-not (Test-Path $wavPath) -or $Force) {
        & ffmpeg -y -v error -ss $StartSec -t $DurSec -i $mixPath -ac 1 -ar 16000 $wavPath
    }
    $winEnd = $StartSec + $DurSec
    $filtered = @()
    foreach ($t in $allTurns) {
        $s = [Math]::Max($StartSec, [double]$t.start)
        $e = [Math]::Min($winEnd, [double]$t.end)
        if ($e -gt $s -and $t.text -ne '$') {
            $filtered += [ordered]@{ start = [Math]::Round($s - $StartSec, 3); end = [Math]::Round($e - $StartSec, 3); speaker = $t.speaker; text = $t.text }
        }
    }
    Save-GroundTruth $filtered 'en' $wavPath $outDir "$base/browsable/ES2004a.Transcript.html"
}

Fetch-Ted -Slug 'arnaud_hoedt_jerome_piron_la_faute_de_l_orthographe' -Lang 'fr' -MaxSec 180
Fetch-Ted -Slug 'joshua_johnson_and_blake_mycoskie_the_secret_to_deeper_conversations' -Lang 'en' -MaxSec 180
Fetch-Ami -StartSec 120 -DurSec 180

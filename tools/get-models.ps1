$ErrorActionPreference = "Stop"
$root = Join-Path $PSScriptRoot "models"
New-Item -ItemType Directory -Force $root | Out-Null
$tar = Join-Path $env:SystemRoot "System32\tar.exe"

$seg = Join-Path $root "pyannote-segmentation-3-0.onnx"
if (-not (Test-Path $seg)) {
    $tgz = Join-Path $root "seg.tar.bz2"
    Invoke-WebRequest "https://github.com/k2-fsa/sherpa-onnx/releases/download/speaker-segmentation-models/sherpa-onnx-pyannote-segmentation-3-0.tar.bz2" -OutFile $tgz
    & $tar -xf $tgz -C $root
    Move-Item (Join-Path $root "sherpa-onnx-pyannote-segmentation-3-0\model.onnx") $seg -Force
    Remove-Item (Join-Path $root "sherpa-onnx-pyannote-segmentation-3-0") -Recurse -Force
    Remove-Item $tgz
}

$emb = Join-Path $root "3dspeaker_campplus_en.onnx"
if (-not (Test-Path $emb)) {
    Invoke-WebRequest "https://github.com/k2-fsa/sherpa-onnx/releases/download/speaker-recongition-models/3dspeaker_speech_campplus_sv_en_voxceleb_16k.onnx" -OutFile $emb
}
$ort = Join-Path $root "onnxruntime.dll"
if (-not (Test-Path $ort)) {
    $nupkg = Join-Path $root "ort.nupkg"
    Invoke-WebRequest "https://api.nuget.org/v3-flatcontainer/microsoft.ml.onnxruntime/1.31.1/microsoft.ml.onnxruntime.1.31.1.nupkg" -OutFile $nupkg
    $zip = Join-Path $root "ort.zip"
    Copy-Item $nupkg $zip
    $extract = Join-Path $root "ort-pkg"
    Expand-Archive $zip $extract -Force
    Copy-Item (Join-Path $extract "runtimes\win-x64\native\onnxruntime.dll") $ort
    Remove-Item $nupkg, $zip -Force
    Remove-Item $extract -Recurse -Force
}

$sf = Join-Path $root "nemotron3_diar_v3.mm-int8.onnx"
if (-not (Test-Path $sf)) {
    & curl.exe -fL --retry 3 -o $sf "https://huggingface.co/ooobo/nemotron-3-diarization-onnx-int8/resolve/main/nemotron3_diar_v3.mm-int8.onnx"
    if ($LASTEXITCODE -ne 0) { throw "sortformer download failed" }
}

$nem = Join-Path $root "nemotron-3.5-int8"
New-Item -ItemType Directory -Force $nem | Out-Null
$nemBase = "https://huggingface.co/laniakita/nemotron-3.5-asr-streaming-0.6b-ONNX/resolve/main"
$pairs = @(
    @("config.json", "config.json"),
    @("decoder_joint.int8.onnx", "decoder_joint.onnx"),
    @("encoder.int8.onnx", "encoder.onnx"),
    @("encoder.int8.onnx.data", "encoder.onnx.data"),
    @("tokenizer.model", "tokenizer.model")
)
foreach ($pair in $pairs) {
    $dst = Join-Path $nem $pair[1]
    if (-not (Test-Path $dst)) {
        & curl.exe -fL --retry 3 -o $dst "$nemBase/$($pair[0])"
        if ($LASTEXITCODE -ne 0) { throw "nemotron download failed: $($pair[0])" }
    }
    if ($pair[0] -eq "encoder.int8.onnx.data") {
        $alias = Join-Path $nem "encoder.int8.onnx.data"
        if (-not (Test-Path $alias)) {
            New-Item -ItemType HardLink -Path $alias -Target $dst | Out-Null
        }
    }
}

$tiny = Join-Path $root "tinyasr"
New-Item -ItemType Directory -Force $tiny | Out-Null
$tinyBase = "https://huggingface.co/TelegramMessenger/TinyASR/resolve/main/models"
$tinyFiles = @(
    @("silero_vad.onnx.gz", "silero_vad.onnx"),
    @("tinypar.tpar.gz", "tinypar.tpar"),
    @("tinylid.bin.gz", "tinylid.bin"),
    @("en-es-it-pt.tzf.gz", "en-es-it-pt.tzf"),
    @("fr-de.tzf.gz", "fr-de.tzf")
)
Add-Type -AssemblyName System.IO.Compression
foreach ($pair in $tinyFiles) {
    $dst = Join-Path $tiny $pair[1]
    if (Test-Path $dst) { continue }
    $gz = Join-Path $tiny $pair[0]
    & curl.exe -fL --retry 3 -o $gz "$tinyBase/$($pair[0])"
    if ($LASTEXITCODE -ne 0) { throw "tinyasr download failed: $($pair[0])" }
    $in = [System.IO.File]::OpenRead($gz)
    $out = [System.IO.File]::Create($dst)
    try {
        $dec = New-Object System.IO.Compression.GZipStream($in, [System.IO.Compression.CompressionMode]::Decompress)
        $dec.CopyTo($out)
    } finally {
        $out.Close()
        $in.Close()
    }
    Remove-Item $gz -Force
}

Write-Output "models ready in $root"

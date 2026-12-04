# tools/get-models.ps1 — fetch diarization MODELS only (data files, no executables).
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

Write-Output "models ready in $root"

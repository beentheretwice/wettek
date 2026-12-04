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

# ONNX Runtime shared library (NuGet package = library distribution, no exe).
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

Write-Output "models ready in $root"

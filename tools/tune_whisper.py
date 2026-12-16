#!/usr/bin/env python3
"""Benchmark faster-whisper decoding configs on local synthetic EN/FR speech and pick the fastest safe config."""
import argparse
import ctypes
import json
import os

os.environ.setdefault("HF_HUB_DISABLE_TELEMETRY", "1")
os.environ.setdefault("DO_NOT_TRACK", "1")
os.environ.setdefault("ANONYMIZED_TELEMETRY", "False")
os.environ.setdefault("CACTUS_TELEMETRY", "0")
os.environ.setdefault("NEEDLE_TELEMETRY", "0")
os.environ.setdefault("TRANSFORMERS_OFFLINE", "1")


def whisper_local_only(model_name: str) -> bool:
    cache = Path.home() / ".cache" / "huggingface" / "hub" / f"models--Systran--faster-whisper-{model_name}"
    if not cache.is_dir():
        alt = os.environ.get("HF_HUB_CACHE") or os.environ.get("HUGGINGFACE_HUB_CACHE")
        if alt:
            cache = Path(alt) / f"models--Systran--faster-whisper-{model_name}"
    if cache.is_dir():
        os.environ["HF_HUB_OFFLINE"] = "1"
        return True
    return False
import string
import subprocess
import sys
import tempfile
import time
from pathlib import Path

EN_1 = (
    "Good morning everyone. Today we are reviewing the quarterly budget, the launch timeline, "
    "and the action items for the engineering and design teams before Friday."
)
EN_2 = (
    "If you have any questions about the roaming offer or the contract renewal, "
    "please send me an email after the call so we can follow up with the customer."
)
FR_1 = (
    "Bonjour à tous. Aujourd'hui nous passons en revue le budget trimestriel, le calendrier de lancement "
    "et les décisions prises avec les équipes techniques avant vendredi prochain."
)
FR_2 = (
    "Nous devons aussi vérifier les prix pour le client à Paris et préparer une présentation "
    "claire pour la réunion de la semaine prochaine avec Vincent et son équipe."
)


def log_progress(done: int, total: int, label: str) -> None:
    print(f"TUNE {json.dumps({'done': done, 'total': total, 'label': label})}", file=sys.stderr, flush=True)


def count_extra_gaps(segments: list, ref_gaps: int) -> int:
    gaps = 0
    for a, b in zip(segments, segments[1:]):
        if b.start - a.end > 12.0:
            gaps += 1
    return max(0, gaps - ref_gaps)


def synth_speech(out_wav: Path) -> None:
    ssml = (
        '<speak version="1.0" xmlns="http://www.w3.org/2001/10/synthesis" xml:lang="fr-FR">'
        f"<p>{EN_1}<break time=\"4000ms\"/>{EN_2}<break time=\"4000ms\"/>"
        f"{FR_1}<break time=\"4000ms\"/>{FR_2}</p></speak>"
    )
    ssml_path = out_wav.with_suffix(".ssml")
    ssml_path.write_text(ssml, encoding="utf-8")
    ps = (
        "Add-Type -AssemblyName System.Speech; "
        "$s = New-Object System.Speech.Synthesis.SpeechSynthesizer; "
        "$voices = $s.GetInstalledVoices() | ForEach-Object { $_.VoiceInfo.Name }; "
        "if ($voices -contains 'Microsoft Hortense Desktop') { $s.SelectVoice('Microsoft Hortense Desktop') } "
        "elseif ($voices -contains 'Microsoft Zira Desktop') { $s.SelectVoice('Microsoft Zira Desktop') }; "
        f"$s.SetOutputToWaveFile('{out_wav}'); "
        f"$x = Get-Content -Raw -Encoding UTF8 '{ssml_path}'; "
        "$s.SpeakSsml($x); $s.Dispose()"
    )
    flags = subprocess.CREATE_NO_WINDOW if os.name == "nt" else 0
    res = subprocess.run(
        ["powershell", "-NoProfile", "-Command", ps],
        capture_output=True,
        creationflags=flags,
        timeout=60,
    )
    if res.returncode != 0 or not out_wav.is_file() or out_wav.stat().st_size < 10_000:
        raise RuntimeError(f"speech synthesis failed: {res.stderr.decode('utf-8', 'replace')[:200]}")


def peak_rss_mb() -> float:
    if os.name != "nt":
        try:
            import resource
            return resource.getrusage(resource.RUSAGE_SELF).ru_maxrss / 1024.0
        except Exception:
            return 0.0

    class PROCESS_MEMORY_COUNTERS(ctypes.Structure):
        _fields_ = [
            ("cb", ctypes.c_ulong),
            ("PageFaultCount", ctypes.c_ulong),
            ("PeakWorkingSetSize", ctypes.c_size_t),
            ("WorkingSetSize", ctypes.c_size_t),
            ("QuotaPeakPagedPoolUsage", ctypes.c_size_t),
            ("QuotaPagedPoolUsage", ctypes.c_size_t),
            ("QuotaPeakNonPagedPoolUsage", ctypes.c_size_t),
            ("QuotaNonPagedPoolUsage", ctypes.c_size_t),
            ("PagefileUsage", ctypes.c_size_t),
            ("PeakPagefileUsage", ctypes.c_size_t),
        ]

    pmc = PROCESS_MEMORY_COUNTERS()
    pmc.cb = ctypes.sizeof(pmc)
    ctypes.windll.kernel32.GetCurrentProcess.restype = ctypes.c_void_p
    ctypes.windll.psapi.GetProcessMemoryInfo.argtypes = [
        ctypes.c_void_p,
        ctypes.POINTER(PROCESS_MEMORY_COUNTERS),
        ctypes.c_ulong,
    ]
    handle = ctypes.windll.kernel32.GetCurrentProcess()
    if ctypes.windll.psapi.GetProcessMemoryInfo(handle, ctypes.byref(pmc), pmc.cb):
        return pmc.PeakWorkingSetSize / (1024.0 * 1024.0)
    return 0.0


def total_ram_gb() -> float:
    if os.name != "nt":
        return float(os.sysconf("SC_PAGE_SIZE") * os.sysconf("SC_PHYS_PAGES") / (1024 ** 3))

    class MEMORYSTATUSEX(ctypes.Structure):
        _fields_ = [
            ("dwLength", ctypes.c_ulong),
            ("dwMemoryLoad", ctypes.c_ulong),
            ("ullTotalPhys", ctypes.c_ulonglong),
            ("ullAvailPhys", ctypes.c_ulonglong),
            ("ullTotalPageFile", ctypes.c_ulonglong),
            ("ullAvailPageFile", ctypes.c_ulonglong),
            ("ullTotalVirtual", ctypes.c_ulonglong),
            ("ullAvailVirtual", ctypes.c_ulonglong),
            ("ullAvailExtendedVirtual", ctypes.c_ulonglong),
        ]

    st = MEMORYSTATUSEX()
    st.dwLength = ctypes.sizeof(st)
    ctypes.windll.kernel32.GlobalMemoryStatusEx(ctypes.byref(st))
    return st.ullTotalPhys / (1024.0 ** 3)


def norm_words(text: str) -> list[str]:
    table = str.maketrans("", "", string.punctuation + "’‘“”«»…—–")
    return text.lower().translate(table).split()


def wer(ref: str, hyp: str) -> float:
    r = norm_words(ref)
    h = norm_words(hyp)
    if not r:
        return 0.0 if not h else 1.0
    prev = list(range(len(h) + 1))
    for i, rw in enumerate(r, 1):
        cur = [i]
        for j, hw in enumerate(h, 1):
            cur.append(min(prev[j] + 1, cur[j - 1] + 1, prev[j - 1] + (0 if rw == hw else 1)))
        prev = cur
    return prev[-1] / len(r)


def main() -> int:
    for stream in (sys.stdout, sys.stderr):
        if hasattr(stream, "reconfigure"):
            stream.reconfigure(encoding="utf-8", errors="replace")
    p = argparse.ArgumentParser()
    p.add_argument("--model", default="small")
    p.add_argument("--cores", type=int, default=0)
    args = p.parse_args()

    import multiprocessing
    from faster_whisper import BatchedInferencePipeline, WhisperModel
    from faster_whisper.audio import decode_audio

    cores = args.cores if args.cores > 0 else min(4, multiprocessing.cpu_count())
    ram_gb = total_ram_gb()
    cands = [(5, 1), (1, 1), (1, 4), (5, 4)] + ([(1, 8)] if ram_gb >= 16 else [])

    with tempfile.TemporaryDirectory(prefix="wettek-tune-") as tmp:
        wav = Path(tmp) / "tune-speech.wav"
        synth_speech(wav)
        audio = decode_audio(str(wav), sampling_rate=16000)
        audio_s = len(audio) / 16000.0

        local_only = whisper_local_only(args.model)
        model = WhisperModel(args.model, device="cpu", compute_type="int8", cpu_threads=cores, local_files_only=local_only)
        baseline_text = ""
        baseline_gaps = 0
        results = []
        for idx, (beam, batch) in enumerate(cands):
            label = f"beam={beam}, batch={batch}, threads={cores}"
            log_progress(idx, len(cands), label)
            t0 = time.perf_counter()
            if batch > 1:
                pipe = BatchedInferencePipeline(model=model)
                segs, _ = pipe.transcribe(
                    audio,
                    batch_size=batch,
                    vad_filter=True,
                    vad_parameters={"min_silence_duration_ms": 500},
                    word_timestamps=True,
                    beam_size=beam,
                )
            else:
                segs, _ = model.transcribe(
                    audio,
                    vad_filter=True,
                    vad_parameters={"min_silence_duration_ms": 500},
                    word_timestamps=True,
                    beam_size=beam,
                )
            seg_list = list(segs)
            text = " ".join(s.text for s in seg_list)
            wall = time.perf_counter() - t0
            if idx == 0:
                baseline_text = text
                baseline_gaps = sum(1 for a, b in zip(seg_list, seg_list[1:]) if b.start - a.end > 12.0)
            dropped = count_extra_gaps(seg_list, baseline_gaps)
            results.append(
                {
                    "beam_size": beam,
                    "batch_size": batch,
                    "wall_s": round(wall, 3),
                    "peak_rss_mb": round(peak_rss_mb(), 1),
                    "wer_vs_ref": round(wer(baseline_text, text), 4),
                    "dropped_spans": dropped,
                }
            )

    ram_budget = min(ram_gb * 1024.0 * 0.25, 4096.0)
    eligible = [r for r in results if r["dropped_spans"] == 0 and r["wer_vs_ref"] <= 0.05 and r["peak_rss_mb"] <= ram_budget]
    best = min(eligible or results, key=lambda r: (r["wall_s"], r["peak_rss_mb"], -r["beam_size"]))
    base_wall = results[0]["wall_s"]
    out = {
        "cpu_threads": cores,
        "beam_size": best["beam_size"],
        "batch_size": best["batch_size"],
        "wall_s": best["wall_s"],
        "baseline_wall_s": base_wall,
        "speedup": round(base_wall / best["wall_s"], 2) if best["wall_s"] > 0 else 1.0,
        "peak_rss_mb": best["peak_rss_mb"],
        "audio_s": round(audio_s, 1),
        "results": results,
    }
    print("RESULT " + json.dumps(out), flush=True)
    return 0


if __name__ == "__main__":
    sys.exit(main())

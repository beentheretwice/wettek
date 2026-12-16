#!/usr/bin/env python3
"""wettek ASR worker: one audio file -> JSON with segments + word timestamps.

Usage:
  python tools/transcribe.py INPUT OUTPUT_JSON [--model small] [--language en] [--prompt-file vocab.txt]

faster-whisper decodes ogg/opus directly (PyAV). VAD (Silero) skips non-speech,
which is the main anti-hallucination lever. Progress lines go to stderr so the
Rust parent can display them.
"""
import argparse
import os
import json
import os
from pathlib import Path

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
import sys

def emit_jsonl(entry: dict) -> None:
    line = (json.dumps(entry, ensure_ascii=False) + "\n").encode("utf-8", errors="replace")
    sys.stdout.buffer.write(line)
    sys.stdout.buffer.flush()

def main() -> int:
    for stream in (sys.stdout, sys.stderr):
        if hasattr(stream, "reconfigure"):
            stream.reconfigure(encoding="utf-8", errors="replace")
    p = argparse.ArgumentParser()
    p.add_argument("input")
    p.add_argument("output")
    p.add_argument("--model", default="small")
    p.add_argument("--language", default=None, help="ISO code; default = auto-detect")
    p.add_argument("--stream", action="store_true", help="emit each segment as a JSON line on stdout as it is decoded")
    p.add_argument("--cpu-threads", type=int, default=0)
    p.add_argument("--beam-size", type=int, default=5)
    p.add_argument("--batch-size", type=int, default=1)
    p.add_argument("--prompt-file", default=None, help="text file used as initial_prompt (names/jargon bias)")
    args = p.parse_args()

    prompt = None
    if args.prompt_file:
        import pathlib

        pf = pathlib.Path(args.prompt_file)
        local = pf.with_name(pf.stem + ".local" + pf.suffix)
        sources = [pf] + ([local] if local.is_file() else [])
        terms = []
        for src in sources:
            try:
                with open(src, encoding="utf-8") as f:
                    terms.extend(
                        line.strip().rstrip(",")
                        for line in f
                        if line.strip() and not line.lstrip().startswith("#")
                    )
            except OSError:
                continue
        prompt = ", ".join(t for t in terms if t) or None

    from faster_whisper import BatchedInferencePipeline, WhisperModel
    from faster_whisper.audio import decode_audio

    print("stage loading-model", file=sys.stderr, flush=True)
    local_only = whisper_local_only(args.model)
    model = WhisperModel(args.model, device="cpu", compute_type="int8", cpu_threads=max(0, args.cpu_threads), local_files_only=local_only)
    print("stage decoding-audio", file=sys.stderr, flush=True)
    audio = decode_audio(args.input, sampling_rate=16000)
    total_s = len(audio) / 16000.0
    chunk_s = 300.0
    n_chunks = max(1, int((total_s + chunk_s - 1) // chunk_s))

    out = {
        "language": None,
        "language_probability": 0.0,
        "segments": [],
    }
    beam = max(1, args.beam_size)

    def consume(segments, offset: float) -> None:
        for seg in segments:
            entry = {
                "start": round(offset + seg.start, 3),
                "end": round(offset + seg.end, 3),
                "text": seg.text.strip(),
                "words": [
                    {
                        "start": round(offset + w.start, 3),
                        "end": round(offset + w.end, 3),
                        "word": w.word,
                        "prob": round(w.probability, 3),
                    }
                    for w in (seg.words or [])
                ],
            }
            out["segments"].append(entry)
            if args.stream:
                try:
                    emit_jsonl(entry)
                except OSError:
                    raise SystemExit(1)

    if args.batch_size > 1:
        pipeline = BatchedInferencePipeline(model=model)
        segments, info = pipeline.transcribe(
            audio,
            batch_size=args.batch_size,
            vad_filter=True,
            vad_parameters={"min_silence_duration_ms": 500},
            word_timestamps=True,
            beam_size=beam,
            initial_prompt=prompt,
            language=args.language,
        )
        out["language"] = info.language
        out["language_probability"] = round(info.language_probability, 3)
        consume(segments, 0.0)
        print(f"progress {total_s:.1f}", file=sys.stderr, flush=True)
    else:
        for idx in range(n_chunks):
            offset = idx * chunk_s
            clip = audio[int(offset * 16000):int(min(total_s, (idx + 1) * chunk_s) * 16000)]
            if len(clip) == 0:
                break
            segments, info = model.transcribe(
                clip,
                vad_filter=True,
                vad_parameters={"min_silence_duration_ms": 500},
                word_timestamps=True,
                beam_size=beam,
                initial_prompt=prompt,
                language=out["language"] or args.language,
            )
            if out["language"] is None:
                out["language"] = info.language
                out["language_probability"] = round(info.language_probability, 3)
            consume(segments, offset)
            print(f"progress {min(total_s, (idx + 1) * chunk_s):.1f}", file=sys.stderr, flush=True)

    with open(args.output, "w", encoding="utf-8") as f:
        json.dump(out, f, ensure_ascii=False, indent=1)
    print(f"done segments={len(out['segments'])} lang={info.language}", file=sys.stderr, flush=True)
    return 0

if __name__ == "__main__":
    sys.exit(main())

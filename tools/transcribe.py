#!/usr/bin/env python3
"""wettek ASR worker: one audio file -> JSON with segments + word timestamps.

Usage:
  python tools/transcribe.py INPUT OUTPUT_JSON [--model small] [--language en] [--prompt-file vocab.txt]

faster-whisper decodes ogg/opus directly (PyAV). VAD (Silero) skips non-speech,
which is the main anti-hallucination lever. Progress lines go to stderr so the
Rust parent can display them.
"""
import argparse
import json
import sys

def main() -> int:
    p = argparse.ArgumentParser()
    p.add_argument("input")
    p.add_argument("output")
    p.add_argument("--model", default="small")
    p.add_argument("--language", default=None, help="ISO code; default = auto-detect")
    p.add_argument("--stream", action="store_true", help="emit each segment as a JSON line on stdout as it is decoded")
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

    from faster_whisper import WhisperModel

    model = WhisperModel(args.model, device="cpu", compute_type="int8")
    segments, info = model.transcribe(
        args.input,
        vad_filter=True,
        vad_parameters={"min_silence_duration_ms": 500},
        word_timestamps=True,
        beam_size=5,
        initial_prompt=prompt,
        language=args.language,
    )

    out = {
        "language": info.language,
        "language_probability": round(info.language_probability, 3),
        "segments": [],
    }
    for seg in segments:
        entry = {
            "start": round(seg.start, 3),
            "end": round(seg.end, 3),
            "text": seg.text.strip(),
            "words": [
                {
                    "start": round(w.start, 3),
                    "end": round(w.end, 3),
                    "word": w.word,
                    "prob": round(w.probability, 3),
                }
                for w in (seg.words or [])
            ],
        }
        out["segments"].append(entry)
        if args.stream:
            print(json.dumps(entry, ensure_ascii=False), flush=True)
        print(f"progress {seg.end:.1f}", file=sys.stderr, flush=True)

    with open(args.output, "w", encoding="utf-8") as f:
        json.dump(out, f, ensure_ascii=False, indent=1)
    print(f"done segments={len(out['segments'])} lang={info.language}", file=sys.stderr, flush=True)
    return 0

if __name__ == "__main__":
    sys.exit(main())

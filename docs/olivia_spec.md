# Olivia — functional spec
Olivia is the subtitle windup (name chosen 2026-11-27; not to be confused with Oliver, the matchmaker). Models, speaker labels, personality, trigger, language, and her role as the boss of subtitles are **DECIDED (2026-12-03)**; a lean crate skeleton exists.

## 1. Purpose
- Makes timestamped subtitles for a video or recording that has none, using speech-to-text.
- Personality: **Perky** (DECIDED, 2026-12-03).
- Workspace: own folder, one binary, one encrypted DB (coding_guidelines §4). Saved files follow the user-accessible-files rule (sane default in her folder; location and folder structure in config).

## 2. Rules
- Engines are local binaries in the llama.cpp style, called as configured (whisper.cpp, a Parakeet CLI, or NeMo-Speech.cpp). Models are never downloaded by Olivia; paths live in config.
- Chinese models (for example a WeSpeaker-based pyannote speaker model) are OK under coding_guidelines §3: using them gives no money or support to China, and they don't phone home.
- Output feeds Tom's 30-60 second passage windows and Sammy's segment summaries
  (`docs/tom_spec.md`, "Vectorizing strategy").
- She makes subtitles when they are missing. Existing subtitles are never overwritten. The output is stored through Daniel as an extract (`method = transcript`), never written into the source file or as a sidecar unless the user asks.
- Permanent output follows the quality rule (coding_guidelines §1): a smaller or compressed model's
  transcript is marked `confidence = low` and queued for regeneration.

- **Models (DECIDED, 2026-12-03):** Parakeet TDT 0.6B v3 and Whisper large-v3-turbo, approved for now and changeable later. Both are listed in config (and may be added to or swapped later without a rule change).
- **Speaker labels (DECIDED, 2026-12-03):** Sortformer v2 is the default. Input is mostly YouTube or personal video, usually one or two speakers and sometimes more. Sortformer v2 supports at most four speakers; when there are more than four, fall back to pyannote community-1 or clustering, configurable. pyannote community-1 uses a WeSpeaker embedding (China-linked authors); it is allowed under coding_guidelines §3 if the weights are used locally with network calls blocked, so using them gives no money or support to China and does not phone home.

  **Sortformer v2 runtime check (Dec 3):** The model is NVIDIA Streaming Sortformer 4spk v2 (NVIDIA, United States; CC-BY-4.0 on the model card). The local runtimes are NeMo-Speech.cpp (NVIDIA, United States, Apache-2.0) and FluidAudio (Fluid Inference, Apache-2.0, on-device Core ML). Fluid Inference's country is unverified; no China link was found. Neither runtime has documented telemetry. Both can auto-download models from Hugging Face if a local path is not given; that is a network call, so Olivia must use local model files only and, when FluidAudio is used, its offline enforcement. With local files and downloads disabled, the chain does not phone home and gives no money or support to China.

- **Trigger (DECIDED, 2026-12-03):** Olivia does not run on every new entry. Daniel calls her only
  when subtitles are missing: (a) when a video is added through Daniel and has no subtitles, or
  (b) when Walter notices missing subtitles. Walter files a missing-subtitles finding (report only)
  and Daniel then calls Olivia; Walter never calls her himself.
- **Language (DECIDED, 2026-12-03):** file clues first (the video's origin, its metadata, title,
  and so on), then auto-detection, which is the way for multilingual files.
- **Boss of subtitles (DECIDED, 2026-12-03):** Olivia determines the language and the number of
  speakers, and records her confidence for each. Daniel is the sole writer: Olivia returns
  `language`, `language_confidence`, `speaker_count`, and `speaker_confidence`, and Daniel writes
  them to the media record (`language` is the existing column; the other three are schema v13).
  Confidence is a number from 0 to 1. `--dry-run` writes nothing.
- **Resource courtesy:** she never slows the device to a crawl (base spec §5c).

## 3. Open questions
Default models, speaker labels, personality (Perky), trigger, language, the Walter-to-Daniel call
path, and Olivia's role as the boss of subtitles are decided (see §1–§2).

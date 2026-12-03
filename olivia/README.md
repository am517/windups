# Olivia

The subtitle windup. She makes timestamped subtitles when a video or recording has none, and only
verifies existing ones when they are already there. Models and speaker labels are configured; she
never downloads a model.

```
olivia verify [--path FILE] [--dry-run] [-j]
olivia transcribe [--path FILE] [--config PATH] [--dry-run] [-j]
```

See `docs/olivia_spec.md`.

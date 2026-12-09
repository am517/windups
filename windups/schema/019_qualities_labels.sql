-- Facts only (decided Dec 8). Qualities are measured (ffprobe, Larry's motion fraction); a label
-- is stored only when a source states it, with that source as provenance. Nothing is guessed and
-- no confidence is kept. Unknown is NULL, never 0.
CREATE TABLE media_qualities (
  file_id          INTEGER PRIMARY KEY REFERENCES files(id) ON DELETE CASCADE,
  has_moving_video INTEGER CHECK (has_moving_video IN (0, 1)),
  has_still_image  INTEGER CHECK (has_still_image IN (0, 1)),
  has_audio        INTEGER CHECK (has_audio IN (0, 1)),
  has_subtitles    INTEGER CHECK (has_subtitles IN (0, 1)),
  has_text         INTEGER CHECK (has_text IN (0, 1)),
  duration_ms      INTEGER,
  motion_fraction  REAL CHECK (motion_fraction BETWEEN 0 AND 1), -- share of sampled frames that change (Larry)
  probed_at        TEXT                                          -- when ffprobe read the streams
);
CREATE TABLE media_labels (
  media_id    INTEGER NOT NULL REFERENCES media(id) ON DELETE CASCADE,
  label       TEXT NOT NULL,                    -- podcast, series, movie, ... as the source says
  source      TEXT NOT NULL,                    -- thetvdb, itunes, legacy, ...
  source_id   TEXT,                             -- the source's own id for the work, when it has one
  url         TEXT,                             -- or the page that states it
  fetched_at  TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
  PRIMARY KEY (media_id, label, source)
);
CREATE INDEX media_labels_label ON media_labels(label);
-- Each settled row's old `kind` becomes a label from source "legacy". Search hits are not works,
-- and a row Jack never identified (lifecycle not_identified) only holds his old guess: no label.
INSERT INTO media_labels(media_id, label, source)
  SELECT id, kind, 'legacy' FROM media
  WHERE status = 'chosen' AND kind IS NOT NULL AND kind NOT IN ('', 'unknown')
    AND coalesce(lifecycle, '') <> 'not_identified';

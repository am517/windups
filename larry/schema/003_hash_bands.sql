-- Larry schema v3: a look-alike index, so similar hashes are found without reading every stored
-- hash. Each look-alike hash is cut into band keys (pieces of a 64-bit hash, groups of minhash
-- values, sampled audio items); files sharing a key with a new file are its only candidates, and
-- only they are compared in full. `space` names what was cut: kind/algo/params.
CREATE TABLE hash_bands (
  space    TEXT NOT NULL,
  band     INTEGER NOT NULL,
  key      INTEGER NOT NULL,
  file_id  INTEGER NOT NULL REFERENCES files(id) ON DELETE CASCADE,
  PRIMARY KEY (space, band, key, file_id)
) WITHOUT ROWID;
CREATE INDEX hash_bands_file ON hash_bands(file_id);

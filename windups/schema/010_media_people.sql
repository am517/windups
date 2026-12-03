-- Links from a media work to a person (or organization) in the people catalog, with a role.
-- Person details live only in the people catalog. person_id is people_entities.id (another
-- catalog, so not a foreign key). The older entities / media_entities tables stay until their
-- rows have been copied over.
CREATE TABLE media_people (
  media_id      INTEGER NOT NULL REFERENCES media(id) ON DELETE CASCADE,
  person_id     INTEGER NOT NULL,
  role          TEXT NOT NULL,
  character     TEXT NOT NULL DEFAULT '',
  ord           INTEGER,
  source        TEXT,
  PRIMARY KEY (media_id, person_id, role, character)
);
CREATE INDEX media_people_person ON media_people(person_id, role);

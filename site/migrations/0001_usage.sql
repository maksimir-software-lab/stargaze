CREATE TABLE usage_counts (
  day TEXT NOT NULL,
  kind TEXT NOT NULL CHECK(kind IN ('visit', 'download', 'active')),
  subject TEXT NOT NULL,
  source TEXT NOT NULL,
  country TEXT NOT NULL,
  version TEXT NOT NULL,
  hits INTEGER NOT NULL DEFAULT 1,
  PRIMARY KEY (day, kind, subject, version)
) WITHOUT ROWID;

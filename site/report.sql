SELECT COUNT(DISTINCT CASE WHEN day = date('now') THEN subject END) AS active_today,
       COUNT(DISTINCT CASE WHEN day >= date('now', '-6 days') THEN subject END) AS active_7d,
       COUNT(DISTINCT subject) AS active_30d
FROM usage_counts WHERE kind = 'active' AND day >= date('now', '-29 days');

SELECT day AS utc_day,
       SUM(CASE WHEN kind = 'visit' THEN hits ELSE 0 END) AS views,
       COUNT(DISTINCT CASE WHEN kind = 'visit' THEN subject END) AS visitors,
       SUM(CASE WHEN kind = 'download' THEN hits ELSE 0 END) AS downloads,
       COUNT(DISTINCT CASE WHEN kind = 'download' THEN subject END) AS downloaders,
       COUNT(DISTINCT CASE WHEN kind = 'active' THEN subject END) AS active_installs
FROM usage_counts WHERE day >= date('now', '-29 days') GROUP BY day ORDER BY day DESC;

WITH traffic AS (
  SELECT events.day, events.subject, events.kind, events.hits, events.country,
         COALESCE(visits.source, events.source) AS source
  FROM usage_counts events LEFT JOIN usage_counts visits
    ON visits.day = events.day AND visits.subject = events.subject AND visits.kind = 'visit'
  WHERE events.kind != 'active' AND events.day >= date('now', '-29 days')
), breakdown AS (
  SELECT 'source' AS dimension, source AS label, kind, hits, subject FROM traffic
  UNION ALL
  SELECT 'country', country, kind, hits, subject FROM traffic
)
SELECT dimension, label, SUM(CASE WHEN kind = 'visit' THEN hits ELSE 0 END) AS views,
       COUNT(DISTINCT CASE WHEN kind = 'visit' THEN subject END) AS visitor_days,
       SUM(CASE WHEN kind = 'download' THEN hits ELSE 0 END) AS downloads
FROM breakdown GROUP BY dimension, label ORDER BY dimension, views DESC, downloads DESC;

SELECT version, SUM(CASE WHEN kind = 'download' THEN hits ELSE 0 END) AS downloads_30d,
       COUNT(DISTINCT CASE WHEN kind = 'active' THEN subject END) AS active_installs_30d
FROM usage_counts WHERE version != '' AND day >= date('now', '-29 days') GROUP BY version;

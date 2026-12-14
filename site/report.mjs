import { execFileSync } from "node:child_process";
import { readFileSync } from "node:fs";

const reports = JSON.parse(execFileSync("wrangler", [
  "d1", "execute", "stargaze-analytics", "--remote", "--json",
  "--command", readFileSync(new URL("./report.sql", import.meta.url), "utf8"),
  ...process.argv.slice(2),
], { encoding: "utf8" }));
const titles = [
  "Opted-in active installations",
  "Daily totals · UTC · estimated visitors and downloaders",
  "Traffic · last 30 days · first source each day",
  "Versions · last 30 days",
];

for (const [index, report] of reports.entries()) {
  console.log(titles.at(index));
  console.table(report.results);
}

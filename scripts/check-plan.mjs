// Fails when the issues of the plan contradict each other. Needs `gh` with access to the repository.
// The plan is every issue with a milestone. A sub-issue is one pull request of its parent.
import { execFile } from "node:child_process";
import { promisify } from "node:util";

const run = promisify(execFile);
const api = async (path) =>
  JSON.parse((await run("gh", ["api", `repos/hatai/hokuchi/${path}`], { maxBuffer: 1 << 28 })).stdout);
const labels = ["core", "runtime", "client", "release"];

const plan = new Map();
for (let page = 1; ; page++) {
  const issues = await api(`issues?state=all&per_page=100&page=${page}`);
  for (const issue of issues) if (issue.milestone && !issue.pull_request) plan.set(issue.number, issue);
  if (issues.length < 100) break;
}

const waiting = [...plan.values()].filter((issue) => issue.issue_dependencies_summary.total_blocked_by > 0);
const blockers = new Map();
const load = async () => {
  for (let issue = waiting.pop(); issue; issue = waiting.pop()) {
    const list = await api(`issues/${issue.number}/dependencies/blocked_by?per_page=100`);
    blockers.set(issue.number, list.map((blocker) => blocker.number));
  }
};
await Promise.all(Array.from({ length: 8 }, load));

const errors = [];
const version = (issue) => issue.milestone.title.slice(1).split(".").reduce((sum, part) => sum * 1000 + Number(part), 0);
const written = (issue) => {
  const section = /^## Depends on\s+((?:- #\d+\s+)+)/m.exec(`${issue.body}\n`);
  return section ? [...section[1].matchAll(/#(\d+)/g)].map((match) => Number(match[1])) : [];
};

for (const [number, issue] of plan) {
  const report = (text) => errors.push(`#${number} ${issue.title}: ${text}`);
  const parent = plan.get(Number(issue.parent_issue_url?.split("/").at(-1)));
  const area = issue.labels.filter((label) => labels.includes(label.name));
  if (area.length !== 1) report(`needs exactly one of the labels ${labels.join(", ")}`);
  if (parent && parent.milestone.number !== issue.milestone.number) report(`is not in the milestone of its parent #${parent.number}`);
  if (parent?.state === "closed" && issue.state === "open") report(`is open, but its parent #${parent.number} is closed`);

  const inText = new Set(written(issue));
  const inApi = new Set(blockers.get(number) ?? []);
  for (const other of inText.difference(inApi)) report(`"Depends on" lists #${other}, but it is not set as "blocked by"`);
  for (const other of inApi.difference(inText)) report(`is blocked by #${other}, but "Depends on" does not list it`);
  for (const other of inApi) {
    if (plan.has(other) && version(plan.get(other)) > version(issue)) report(`is blocked by #${other} of a later milestone`);
  }
}

// A release waits for every issue of its milestone, directly or through others. A sub-issue counts through its parent.
for (const [number, issue] of plan) {
  if (!issue.title.startsWith("Release v") || issue.state === "closed") continue;
  const reached = new Set([number]);
  for (const next of reached) for (const other of blockers.get(next) ?? []) reached.add(other);
  for (const [other, { milestone, parent_issue_url }] of plan) {
    if (milestone.number === issue.milestone.number && !parent_issue_url && !reached.has(other)) {
      errors.push(`#${number} ${issue.title}: does not wait for #${other}`);
    }
  }
}

const done = new Set();
const visit = (number, path) => {
  if (path.includes(number)) errors.push(`cycle: ${[...path.slice(path.indexOf(number)), number].map((n) => `#${n}`).join(" waits for ")}`);
  if (path.includes(number) || done.has(number)) return;
  for (const other of blockers.get(number) ?? []) visit(other, [...path, number]);
  done.add(number);
};
for (const number of plan.keys()) visit(number, []);

if (plan.size === 0) errors.push("found no issue with a milestone, so this check no longer works");
if (errors.length > 0) {
  console.error(errors.join("\n"));
  process.exit(1);
}
console.log(`${plan.size} issues agree.`);

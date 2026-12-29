// Fails when .agents/skills, .claude/skills, and skills-lock.json disagree.
// The files of a skill live in .agents/skills. .claude/skills holds only symlinks to them.
import { existsSync, lstatSync, readFileSync, readdirSync, readlinkSync } from "node:fs";

process.chdir(new URL("..", import.meta.url).pathname);

const locked = Object.keys(JSON.parse(readFileSync("skills-lock.json", "utf8")).skills);
const names = new Set([...locked, ...readdirSync(".agents/skills"), ...readdirSync(".claude/skills")]);
const errors = [];

for (const name of [...names].sort()) {
  const target = `../../.agents/skills/${name}`;
  const link = lstatSync(`.claude/skills/${name}`, { throwIfNoEntry: false });
  if (!locked.includes(name)) errors.push(`${name}: not in skills-lock.json`);
  if (!existsSync(`.agents/skills/${name}/SKILL.md`)) errors.push(`${name}: .agents/skills/${name}/SKILL.md is missing`);
  if (!link?.isSymbolicLink() || readlinkSync(`.claude/skills/${name}`) !== target) {
    errors.push(`${name}: .claude/skills/${name} must be a symlink to ${target}`);
  }
}

if (errors.length > 0) {
  console.error(errors.join("\n"));
  console.error("\nInstall skills with: npx skills add <source> -p -a universal -a claude-code -s <skill>");
  process.exit(1);
}

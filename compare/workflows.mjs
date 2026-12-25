// Asks the parser that GitHub publishes with its language server which random
// workflows it takes. Each case is a workflow, and the answer is the mistakes
// that it finds, or nothing.
import { convertWorkflowTemplate, NoOperationTraceWriter, parseWorkflow } from "@actions/workflow-parser";

const [count, seed] = process.argv.slice(2).map(Number);
let state = seed + 1;

function random() {
  state = (state + 0x6d2b79f5) | 0;
  let mixed = Math.imul(state ^ (state >>> 15), 1 | state);
  mixed = (mixed + Math.imul(mixed ^ (mixed >>> 7), 61 | mixed)) ^ mixed;
  return ((mixed ^ (mixed >>> 14)) >>> 0) / 4294967296;
}

const pick = (list) => list[Math.floor(random() * list.length)];

const TIMES = [
  ...Array(10).fill("17 5 * * *"), "@daily", "61 5 * * *", "17 5 * *", "17 5 * * * *", "17 5 * * 7",
  "17 5 * * 0-6", "17 5 ? * *", "17 5 * * mon", "17 5 * * MON-fri", "17 5 * jan *", "*/7 5 * * *",
  "17-5 5 * * *", "17/5 5 * * *", "", " ", "soon", " 17 5 * * *", "17 5 * * * ", "17  5 * * *",
  "17\t5 * * *", "17 5 * * 1,", "17 5 0 * *", "17 24 * * *", "0017 5 * * *", "*/0 5 * * *",
  "17 5 30 2 *", "17 5 * * 1-1", "* * * * */9", "17 5 * * **", "17 5 * * fri-sun", "17 5 */2 * 1",
  "17 5 * * 1-5/2", "17 5 * * 1/2/3", "17 5 * * 1-2-3", "TZ=UTC 17 5 * * *", "*/60 5 * * *",
  "17 5 * monday *", "17 5 * * -1", "* 5 1,15 * *", "17 5 * feb-mar/1 *", "17 5 * 1. *", "1.0 5 * * *", "1e1 5 * * *", "17 5 * * *.", "17 5 * * sun,1-3",
];

function text(value) {
  const ways = [JSON.stringify(value), `'${value}'`];
  if (value && value === value.trim() && !"*@".includes(value[0]) && !value.includes("\t")) ways.push(value);
  return pick(ways);
}

function entry() {
  const parts = [];
  if (random() < 0.93) parts.push(`cron: ${text(pick(TIMES))}`);
  else if (random() < 0.6) parts.push(`cron: ${pick(["", "null", "~", "5", "true", "[a]", "{a: b}"])}`);
  if (random() < 0.2) parts.push(`timezone: ${pick(["Europe/Berlin", "UTC", "", "''", "[a]"])}`);
  if (random() < 0.05) parts.push(pick(["corn: 17 5 * * *", "zone: UTC", "Cron: 17 5 * * *", "cron: 17 6 * * *", "<<: {cron: 17 5 * * *}"]));
  if (parts.length === 0) return pick(["", "{}", "17 5 * * *", "[]"]);
  return parts.join("\n      ");
}

function workflow() {
  const start = pick([...Array(12).fill("on:"), "On:", "true:", "ON:", "'on':", '"on":', "on: # when"]);
  const push = random() < 0.2 ? "  push:\n" : "";
  let schedule;
  if (random() < 0.94) {
    const entries = Array.from({ length: pick([1, 1, 2, 3]) }, () => `    - ${entry()}\n`);
    schedule = `  schedule:\n${entries.join("")}`;
  } else {
    schedule = pick([
      "  schedule:\n", "  schedule: []\n", "  schedule: '17 5 * * *'\n", "  schedule:\n    cron: 17 5 * * *\n",
      "  schedule:\n    - cron: 17 5 * * *\n  schedule:\n    - cron: 17 6 * * *\n",
      "  schedules:\n    - cron: 17 5 * * *\n", "  Schedules:\n    - cron: 17 5 * * *\n",
      "  Schedule:\n    - cron: 17 5 * * *\n", "  schedule: null\n",
    ]);
  }
  if (random() < 0.05) schedule = "  schedule:\n    - &a {cron: 17 5 * * *}\n    - *a\n";
  if (random() < 0.03) schedule = `  <<: {schedule: [{cron: 17 5 * * *}]}\n${schedule}`;
  let on = `${start}\n${push}${schedule}`;
  if (random() < 0.03) {
    on = pick(["on: schedule\n", "on: [schedule]\n", "on: [push, schedule]\n", "on: {schedule: [{cron: 17 5 * * *}]}\n"]);
  }
  return `${on}jobs:\n  a:\n    runs-on: ubuntu-latest\n    steps:\n      - run: a\n`;
}

async function ask(content) {
  const file = { name: "a.yml", content };
  const parsed = parseWorkflow(file, new NoOperationTraceWriter());
  if (parsed.value) await convertWorkflowTemplate(parsed.context, parsed.value);
  const mistakes = parsed.context.errors.getErrors().map((error) => error.rawMessage ?? error.message);
  return [...new Set(mistakes)].join("; ").replace(/\s+/g, " ");
}

async function main() {
  for (let number = 0; number < count; number += 1) {
    const content = workflow();
    console.log(`${Buffer.from(content).toString("hex")}\t${await ask(content)}`);
  }
}

main();

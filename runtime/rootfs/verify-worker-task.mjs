// R1-B2 host-side driver: create a Bot + file task through the engine RPC,
// wait for the DSH Worker, accept the subtask, and print the final state.
//
// Usage:
//   SUJINN_SERVER=ws://127.0.0.1:18787/rpc SUJINN_TOKEN=... TASK_CWD=/var/lib/sujinn/workspace \
//     node runtime/rootfs/verify-worker-task.mjs

import { randomUUID } from 'node:crypto';

const url = process.env.SUJINN_SERVER;
const token = process.env.SUJINN_TOKEN;
const workDir = process.env.TASK_CWD || '/var/lib/sujinn/workspace';
if (!url || !token) {
  console.error('SUJINN_SERVER and SUJINN_TOKEN are required');
  process.exit(2);
}

const ws = new WebSocket(url);
const pending = new Map();
let nextId = 1;
let resolveHello;
let helloReject;
const hello = new Promise((resolve, reject) => {
  resolveHello = resolve;
  helloReject = reject;
});

function rejectAll(error) {
  helloReject?.(error);
  for (const p of pending.values()) p.reject(error);
  pending.clear();
}

ws.addEventListener('message', (event) => {
  let msg;
  try {
    msg = JSON.parse(event.data);
  } catch {
    return;
  }
  if (msg.t === 'res') {
    const p = pending.get(msg.id);
    if (!p) return;
    pending.delete(msg.id);
    if (msg.ok) p.resolve(msg.r);
    else p.reject(new Error(JSON.stringify(msg.e)));
  } else if (msg.t === 'hello.ok') {
    resolveHello(msg);
  } else if (msg.t === 'ping') {
    ws.send(JSON.stringify({ t: 'pong', ts: msg.ts ?? 0 }));
  }
});
ws.addEventListener('error', () => rejectAll(new Error('websocket error')));
ws.addEventListener('close', () => {
  rejectAll(new Error('websocket closed'));
});

function request(method, params, idempotent = false) {
  const id = nextId++;
  const frame = { t: 'req', id, m: method, p: params };
  if (idempotent) frame.idem = randomUUID();
  return new Promise((resolve, reject) => {
    pending.set(id, { resolve, reject });
    ws.send(JSON.stringify(frame));
  });
}

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
await new Promise((resolve, reject) => {
  if (ws.readyState === 1) return resolve();
  ws.addEventListener('open', resolve, { once: true });
  ws.addEventListener('error', reject, { once: true });
});
ws.send(JSON.stringify({
  t: 'hello', protocol: 1, min_server: 1,
  client: { name: 'sujinn-worker-task-gate', version: '0.1' },
  capabilities: ['chat'], token,
}));
await hello;
console.log('connected');

await request('settings.set', { key: 'approval.policy', value: 'plan' }, true);
console.log('approval.policy=plan');
const bot = await request('bots.create', {
  name: `WorkerGate-${Date.now()}`,
  role: '文件任务 Worker',
  prompt: '使用会话提供的固定工具完成文件任务；不得使用任意 shell。',
  backend: 'dsh',
  permission: 'write',
}, true);
const botId = bot.bot.id;
console.log('bot', botId);

const created = await request('tasks.create', {
  title: 'R1-B2 固定工具任务',
  goal: '使用固定工具在任务工作区写入 done.txt',
  spec: '使用固定工具创建 done.txt；不得使用任意 shell。',
  cwd: workDir,
  complexity: 'simple',
  subtasks: [{
    title: '写入 done.txt',
    description: '使用固定工具 file_write 创建 done.txt',
    acceptance: 'done.txt 存在，内容为 done by sujinn fixed tool',
    bot_id: botId,
    kind: 'write',
  }],
}, true);
const taskId = created.task.id;
console.log('task', taskId, 'status', created.task.status);

const approval = created.approval;
if (!approval) {
  console.error('FAIL: expected a task_plan approval for policy=plan');
  ws.close();
  process.exit(1);
}
console.log('plan approval', approval.id);
const resolved = await request('approvals.resolve', {
  approval_id: approval.id,
  approved: true,
}, true);
console.log('plan approved', JSON.stringify({
  approval: resolved.approval?.status,
  task: resolved.task?.status,
}));

let detail = created;
let awaitingReview = false;
for (let i = 0; i < 180; i++) {
  detail = await request('tasks.get', { task_id: taskId });
  const sub = detail.subtasks[0];
  console.log('state', detail.task.status, sub?.status);
  if (sub?.status === 'awaiting_review') {
    awaitingReview = true;
    break;
  }
  if (['done', 'failed', 'cancelled', 'interrupted', 'paused'].includes(detail.task.status) ||
      ['failed', 'cancelled', 'interrupted'].includes(sub?.status)) {
    break;
  }
  await sleep(500);
}
if (!awaitingReview) {
  console.error('FAIL: worker did not reach awaiting_review', JSON.stringify({
    task: detail.task.status,
    subtask: detail.subtasks[0]?.status,
    error: detail.subtasks[0]?.last_error,
  }));
  ws.close();
  process.exit(1);
}
const acceptance = await request('subtasks.accept', {
  subtask_id: detail.subtasks[0].id,
}, true);
console.log('accepted', JSON.stringify({
  subtask: acceptance.subtask?.status,
  task: acceptance.task?.status,
}));

for (let i = 0; i < 40; i++) {
  detail = await request('tasks.get', { task_id: taskId });
  if (detail.task.status !== 'active') break;
  await sleep(250);
}
console.log('final', JSON.stringify({
  task: detail.task.status,
  subtask: detail.subtasks[0]?.status,
  result: detail.subtasks[0]?.result,
  error: detail.subtasks[0]?.last_error,
}));
ws.close();
if (detail.task.status !== 'done' || detail.subtasks[0]?.status !== 'done') {
  process.exit(1);
}

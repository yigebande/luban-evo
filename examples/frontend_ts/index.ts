import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { loadGameTables } from './generated/game_tables.mjs';
import type { GameTables } from './generated/game_tables.d.ts';

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const protoDir = path.resolve(__dirname, '../../protobuf');
const bytesDir = path.resolve(__dirname, '../../build/bytes');

const tables: GameTables = await loadGameTables(protoDir, bytesDir);

console.log('=== [Frontend TypeScript/Node] 成功使用同一份 .proto 解码 .bytes ===');
console.log(
  `加载统计: Items=${tables.items.size}, Buffs=${tables.buffs.size}, Tools=${tables.tools.size}, Tasks=${tables.tasks.size}, Activities=${tables.activities.size}\n`
);

console.log('--- 客户端道具 Tooltip 渲染模拟 (Tool + Item + Buff) ---');
for (const tool of tables.tools.values()) {
  const item = tables.items.get(tool.item_id);
  const buff = tables.buffs.get(tool.buff_id);
  if (!item || !buff) {
    throw new Error(`引用缺失: tool.item_id=${tool.item_id}, buff_id=${tool.buff_id}`);
  }
  console.log(`[Tool #${tool.tool_id}] [${item.quality}] ${item.name} (item_id=${tool.item_id}, ${item.kind})`);
  console.log(`  描述: ${item.description}`);
  console.log(`  耐久: ${tool.durability} | 被动: ${buff.name} (+${buff.bonus_value}, ${buff.duration}s)`);
}

console.log('\n--- 客户端活动面板渲染模拟 (Activity + Task + Reward) ---');
for (const act of tables.activities.values()) {
  console.log(`活动: ${act.name} (ID=${act.id})`);
  for (const tid of act.task_ids) {
    const task = tables.tasks.get(tid);
    if (!task) throw new Error(`任务缺失: ${tid}`);
    const rewards = task.rewards
      .map((r) => `${tables.items.get(r.item_id)?.name ?? r.item_id} x${r.count}`)
      .join(', ');
    console.log(
      `  * ${task.name} [Lv.${task.condition.min_level}+ / 目标 ${task.condition.target_count}次] -> ${rewards}`
    );
  }
  const finalRewards = act.final_rewards
    .map((r) => `${tables.items.get(r.item_id)?.name ?? r.item_id} x${r.count}`)
    .join(', ');
  console.log(`  ★ 终极奖励: ${finalRewards}`);
}

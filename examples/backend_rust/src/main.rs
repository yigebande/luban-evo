mod generated;

use std::path::PathBuf;

use anyhow::Result;
use generated::{GameTables, Quality, item::ItemEnum};

fn main() -> Result<()> {
    let bytes_dir = std::env::args()
        .nth(1)
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("../../build/bytes"));

    let tables = GameTables::load_from_dir(&bytes_dir)?;
    println!("=== [Backend Rust] 成功从 {} 加载全量游戏配置 ===", bytes_dir.display());
    println!(
        "加载统计: Items={}, Buffs={}, Tools={}, Tasks={}, Activities={}\n",
        tables.items.len(),
        tables.buffs.len(),
        tables.tools.len(),
        tables.tasks.len(),
        tables.activities.len()
    );

    println!("--- 工具装备校验与跨表解析 (Tool -> Item + Buff) ---");
    for tool in tables.tools.values() {
        let item = tables
            .resolve_tool_item_id(tool)
            .expect("导出前已校验，Tool.item_id 必然存在");
        let buff = tables
            .resolve_tool_buff_id(tool)
            .expect("导出前已校验，Tool.buff_id 必然存在");

        let kind = ItemEnum::try_from(item.kind).unwrap_or(ItemEnum::Unknown);
        let quality = Quality::try_from(item.quality).unwrap_or(Quality::Unknown);

        println!(
            "工具 #{} [{}] (item_id={}, 品质={:?}, 分类={:?}, 耐久={}) -> 触发Buff [{}]: +{} ({}s)",
            tool.tool_id,
            item.name,
            tool.item_id,
            quality,
            kind,
            tool.durability,
            buff.name,
            buff.bonus_value,
            buff.duration
        );
    }

    println!("\n--- 活动发奖结算模拟 (Activity -> Task -> Reward -> Item) ---");
    for act in tables.activities.values() {
        println!("活动 #{} [{}]:", act.id, act.name);
        for task in tables.resolve_activity_task_ids(act) {
            let cond = task.condition.unwrap_or_default();
            let reward_text: Vec<String> = task
                .rewards
                .iter()
                .map(|r| {
                    let name = tables
                        .items
                        .get(&r.item_id)
                        .map(|i| i.name.as_str())
                        .unwrap_or("<?>");
                    format!("{name} x{}", r.count)
                })
                .collect();
            println!(
                "  - 任务 #{} [{}] (等级>={}, 目标={}次) 奖励: {}",
                task.id,
                task.name,
                cond.min_level,
                cond.target_count,
                reward_text.join(", ")
            );
        }

        let final_text: Vec<String> = act
            .final_rewards
            .iter()
            .map(|r| {
                let name = tables
                    .items
                    .get(&r.item_id)
                    .map(|i| i.name.as_str())
                    .unwrap_or("<?>");
                format!("{name} x{}", r.count)
            })
            .collect();
        println!("  => 活动终极奖励: {}", final_text.join(", "));
    }

    Ok(())
}

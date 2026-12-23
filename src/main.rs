use std::path::PathBuf;

use anyhow::{Context, Result, bail};
use clap::{Parser, Subcommand, ValueEnum};

use luban_evo::codegen::{generate_rust, generate_ts};
use luban_evo::exporter::{export_all_bytes, inspect_bytes};
use luban_evo::schema::SchemaCatalog;
use luban_evo::storage::ConfigDb;

#[derive(Parser)]
#[command(
    name = "luban-evo",
    version,
    about = "Protobuf 表头定义 + SQLite 内容存储 + 二进制 .bytes 导出工具链"
)]
struct Cli {
    /// proto 定义所在目录
    #[arg(long, default_value = "protobuf", global = true)]
    proto_dir: PathBuf,

    /// 表入口 proto 文件名
    #[arg(long, default_value = "tables.proto", global = true)]
    tables_proto: String,

    /// SQLite 配置库文件路径
    #[arg(long, default_value = "data/config.db", global = true)]
    db: PathBuf,

    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
enum Commands {
    /// 校验 proto 表头结构并打印对象树
    Schema {
        #[command(subcommand)]
        action: SchemaAction,
    },
    /// 根据 proto 表头在 SQLite 中初始化表结构、外键与索引
    Init {
        /// 重建表结构（清空已有表）
        #[arg(long)]
        reset: bool,
    },
    /// 从 JSON 种子文件批量导入配置内容到 SQLite
    Import {
        /// JSON 文件路径
        file: PathBuf,
    },
    /// 插入或更新单行表内容（JSON 格式）
    Put {
        /// 表名，例如 ItemTable
        table: String,
        /// 行 JSON 字符串
        json: String,
    },
    /// 删除指定主键的行（受外键保护）
    Delete {
        /// 表名，例如 ItemTable
        table: String,
        /// 主键值
        pk: String,
    },
    /// 查询表内容（支持 SQL WHERE 条件与索引加速）
    List {
        /// 表名，例如 ItemTable
        table: String,
        /// 可选 SQL WHERE 条件，例如 "kind = 4" 或 "name LIKE '%斧%'"
        #[arg(long = "where")]
        where_clause: Option<String>,
    },
    /// 执行全库数据完整性校验（外键、非空引用、过滤条件、枚举）
    Validate,
    /// 校验并将全库配置导出为标准 Protobuf .bytes 文件
    Export {
        /// .bytes 导出目录
        #[arg(long, default_value = "build/bytes")]
        out: PathBuf,
    },
    /// 解码并查看导出的 .bytes 文件内容
    Inspect {
        /// 表名，例如 ToolTable
        table: String,
        /// .bytes 文件路径
        file: PathBuf,
    },
    /// 从同一份 .proto 生成前后端代码与强类型表加载器
    Codegen {
        /// 目标语言
        #[arg(long, value_enum)]
        lang: CodegenLang,
        /// 输出目录
        #[arg(long)]
        out: PathBuf,
    },
    /// 启动可视化多维配置表编辑器（Rust GPUI；参考 DBX 的紧凑数据库客户端界面）
    Ui {
        /// 启动后直接打开的表名（默认打开表定义顺序中的第一张表）
        #[arg(long)]
        table: Option<String>,
    },
}

#[derive(Subcommand)]
enum SchemaAction {
    /// 校验表头定义并打印表结构树
    Check,
}

#[derive(Copy, Clone, ValueEnum)]
enum CodegenLang {
    Rust,
    Ts,
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    let catalog = SchemaCatalog::load(&cli.proto_dir, &cli.tables_proto)?;

    match cli.command {
        Commands::Schema {
            action: SchemaAction::Check,
        } => {
            println!("Schema validation passed!");
            println!("{}", catalog.print_tree());
        }
        Commands::Init { reset } => {
            let mut db = ConfigDb::open(&cli.db)?;
            if reset {
                let ddls = db.init_schema(&catalog, true)?;
                println!(
                    "Initialized SQLite database at {} ({} tables, {} DDL statements). 已按 --reset 清空并重建。",
                    cli.db.display(),
                    catalog.tables.len(),
                    ddls.len()
                );
            } else {
                let ddls = db.sync_schema(&catalog)?;
                println!(
                    "Initialized / synced SQLite database at {} ({} tables, {} DDL statements). 已自动对齐 Proto 结构，保留现有数据。",
                    cli.db.display(),
                    catalog.tables.len(),
                    ddls.len()
                );
            }
        }
        Commands::Import { file } => {
            let raw = std::fs::read_to_string(&file)
                .with_context(|| format!("读取种子文件失败: {}", file.display()))?;
            let seed: serde_json::Value = serde_json::from_str(&raw)
                .with_context(|| format!("解析 JSON 失败: {}", file.display()))?;
            let mut db = open_synced(&cli.db, &catalog)?;
            let counts = db.import_seed(&catalog, &seed)?;
            println!("Imported seed data into {}:", cli.db.display());
            for (table, count) in counts {
                println!("  - {table}: {count} rows");
            }
        }
        Commands::Put { table, json } => {
            let val: serde_json::Value = serde_json::from_str(&json).context("解析行 JSON 失败")?;
            let mut db = open_synced(&cli.db, &catalog)?;
            let pk = db.upsert_row(&catalog, &table, &val)?;
            let pk_field = &catalog.find_table(&table).unwrap().primary_key_field;
            println!("Upserted 1 row into {table} ({pk_field}={pk}, validated).");
        }
        Commands::Delete { table, pk } => {
            let mut db = open_synced(&cli.db, &catalog)?;
            let affected = db.delete_row(&catalog, &table, &pk)?;
            if affected == 0 {
                bail!("未找到 {table} 主键为 {pk} 的行");
            }
            println!("Deleted {affected} row from {table} (pk={pk}).");
        }
        Commands::List {
            table,
            where_clause,
        } => {
            let db = open_synced(&cli.db, &catalog)?;
            let rows = db.query_rows(&catalog, &table, where_clause.as_deref())?;
            println!("{}", serde_json::to_string_pretty(&rows)?);
        }
        Commands::Validate => {
            let db = open_synced(&cli.db, &catalog)?;
            let report = db.validate_all(&catalog)?;
            println!("Validation passed!");
            for line in report {
                println!("  - {line}");
            }
        }
        Commands::Export { out } => {
            let db = open_synced(&cli.db, &catalog)?;
            let manifest = export_all_bytes(&db, &catalog, &out)?;
            println!(
                "Exported {} tables to {}:",
                manifest.tables.len(),
                out.display()
            );
            for entry in &manifest.tables {
                println!(
                    "  - {} -> {} ({} rows, {} bytes)",
                    entry.table, entry.file, entry.row_count, entry.byte_size
                );
            }
        }
        Commands::Inspect { table, file } => {
            let json = inspect_bytes(&catalog, &table, &file)?;
            println!("{}", serde_json::to_string_pretty(&json)?);
        }
        Commands::Codegen { lang, out } => {
            let files = match lang {
                CodegenLang::Rust => generate_rust(&catalog, &out)?,
                CodegenLang::Ts => generate_ts(&catalog, &out)?,
            };
            println!("Generated {} files in {}:", files.len(), out.display());
            for f in files {
                println!("  - {}", f.display());
            }
        }
        Commands::Ui { table } => {
            let config = luban_evo::ui::EditorConfig {
                proto_dir: cli.proto_dir.clone(),
                tables_proto: cli.tables_proto.clone(),
                db_path: cli.db.clone(),
            };
            luban_evo::ui::run_editor(config, table)?;
        }
    }

    Ok(())
}

/// 所有读写命令先让 SQLite 自动对齐当前 Proto：直接改 proto 后无需 init / reset，
/// 数据不会因为结构不同步而丢失。真正清空数据仍然只在显式 `init --reset` 时发生。
fn open_synced(db_path: &std::path::Path, catalog: &SchemaCatalog) -> Result<ConfigDb> {
    let mut db = ConfigDb::open(db_path)?;
    db.sync_schema(catalog)
        .with_context(|| format!("自动对齐 SQLite 结构失败: {}", db_path.display()))?;
    Ok(db)
}

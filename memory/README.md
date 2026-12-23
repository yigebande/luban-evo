# luban-evo 开发记忆索引

每次对话开发完成后在此目录持久化架构决策、踩坑记录与待办事项。

- [2026-12-20：表头 Proto 定义、SQLite 存储与 .bytes 导出最小闭环 Demo](./2026-12-20-proto-sqlite-demo.md)
- [2026-12-20：全表独立主键约束与自增主键（auto_increment）](./2026-12-20-independent-autoincrement-pk.md)
- [2026-12-21：可视化多维配置表编辑器（首版 egui 实现，已迁移至 GPUI）：目录树、对象/枚举库、引用条件、导出端、索引搜索](./2026-12-21-visual-table-editor.md)
- [2026-12-21：视觉交互层迁移到 Rust GPUI（gpui-kit 1.0）+ MIT License；参考 DBX 重写界面](./2026-12-21-gpui-rewrite.md)
- [2026-12-21：列表编辑器 Stack Overflow 修复（轻量 Button + 8MB 栈）、撤销/重做、新建表初始字段含主键/列表](./2026-12-21-gpui-followup-stack-undo.md)
- [2026-12-21：列表项逐字段编辑器（list<object> 修改 / 删除 / 草稿双阶段保存）](./2026-12-21-gpui-list-item-editor.md)
- [2026-12-22：配置表右键菜单 / 重命名 / 删除 / 拖放，默认白色主题与字体、文案精简](./2026-12-22-table-menu-white-theme.md)
- [2026-12-22：表结构页 / 字段修改与删除迁移，枚举弹窗光圈修复、对象与枚举序号标号](./2026-12-22-table-structure-and-ui-fixes.md)
- [2026-12-22：自增主键起点（auto_increment_start）](./2026-12-22-auto-increment-start.md)
- [2026-12-23：表结构草稿显式保存 + 字段拖放 / ↑↓ 排序](./2026-12-23-schema-draft-field-order.md)
- [2026-12-23：目录管理（新建 / 重命名 / 删除）+ 表说明内联编辑 + 移除表设置](./2026-12-23-folder-management-inline-description.md)
- [2026-12-23：侧栏 VSCode 风图标按钮 + 目录树空白处根目录菜单](./2026-12-23-sidebar-icon-toolbar-root-menu.md)
- [2026-12-23：许可证切换为 MIT + NO CLAUDE（MITNC-1.0）](./2026-12-23-license-mitnc.md)
- [2026-12-23：Zed 式工作台刷新、虚拟化网格与编辑安全加固（菜单/标签/四页重构、性能与三轮评审）](./2026-12-23-zed-workspace-refresh.md)
- [2026-12-23：工作台收敛第二轮（迁移序列、局部 Undo、过滤语法、引用选择器与子表单键盘边界）](./2026-12-23-workspace-hardening-round2.md)
- [2026-12-23：直接改 Proto 自动对账（不再重编 / 坏索引修复 / 保数据迁移）+ 表内嵌套定义（枚举与对象树）](./2026-12-23-proto-auto-reconcile-and-nested-types.md)
- [2026-12-23：属性抽屉就地编辑（标量输入框 / 枚举下拉 + 滚动条）、四分类类型下拉搜索、表结构拖动排序滑动动画](./2026-12-23-inspector-inline-enum-and-type-dropdown.md)
- [2026-12-23：字段表单与表结构操作列对齐、类型下拉改为不撑高弹窗的延迟浮层](./2026-12-23-form-alignment-and-dropdown-overlay.md)
- [2026-12-23：固定双栏字段弹窗、长结果滚动条与属性抽屉嵌套滚动隔离](./2026-12-23-fixed-field-canvas-and-nested-scroll-isolation.md)
- [2026-12-24：表头 / 枚举锚定下拉、字段类型菜单对齐与属性抽屉标题精简](./2026-12-24-anchored-dropdowns-and-dismissible-hints.md)

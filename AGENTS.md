# luban-evo 游戏配置项目
## 简介
这是一个以 [luban](https://www.datable.cn/) 为灵感而设计的一个超越 luban 的使用体验的游戏配置项目。

## 为什么要设计这个项目
### luban 的痛点
luban 是一个优秀的游戏配置项目，能够支撑绝大多数的游戏配置开发，但是在实际开发过程中，开发和策划经常遇到以下痛点：
- luban 使用 Excel xlsx 表格作为游戏配置内容载体，数据存储和视觉交互耦合，是痛点的根源
- 没有索引，搜索某个字段非常困难
- 没有外键关联，在某些关联性非常强的表格里，经常遇到“Shotgun Surgery”
- git 跟踪不方便，git diff 难以阅读，而且必须转换成 csv 才能阅读
- luban 依靠单元格合并来划定复杂表头的边界，在遇到 merge conflict 时，需要先将 xlsx 转换成 csv 然后再 merge，再转换为 xlsx，但是 xlsx -> csv -> xlsx 会损失掉表头信息

## luban-evo 存在的理由

除了解决掉 luban 的痛点之外，还要更加适配我自己的游戏开发，至于个性化需求，暂时还不明确，后续会出现

## 技术栈

```
数据存储层：proto（表头定义，表结构定义，项目 API/结构体源文件），SQLite（表实际内容存储，索引构建）
视觉交互层：Rust GPUI
```

## 开发过程需要注意的事情

1. 已从 `videos/无感设计_bilibili_BV1pBUAz9Er1.mp4` 提炼“无感设计”原则并沉淀为项目 skill：[.agents/skills/wugan-design/SKILL.md](.agents/skills/wugan-design/SKILL.md)。后续进行视觉交互层（Rust GPUI）开发时，必须激活并严格遵循该 skill 的原则。
2. 每次完成一轮对话的开发，都应在当前项目的 `memory` 文件夹下下持久化 memory，
3. 使用协作式提交写 git commit
4. `docs` 里面存放给用户和开发者看的技术文档，你可以编写软件的使用说明、开发过程中的约定、架构设计等等，目前 `protobuf` 文件夹有我写的一些示例，你先解决示例中的问题 
